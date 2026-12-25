//! Lazily initialised ONNX sessions held in AiState.
//!
//! Each getter downloads and verifies its models on first use under the shared
//! initialisation lock and keeps the sessions for later calls.

use anyhow::Result;
use ort::session::Session;
use std::sync::Arc;
use std::sync::Mutex;
use tauri::Emitter;
use tokenizers::Tokenizer;
use tokio::sync::Mutex as TokioMutex;

use super::{
    AiState, CLIP_MODEL_FILENAME, CLIP_MODEL_SHA256, CLIP_MODEL_URL, CLIP_TOKENIZER_FILENAME,
    CLIP_TOKENIZER_URL, ClipModels, DECODER_FILENAME, DECODER_SHA256, DECODER_URL,
    DENOISE_FILENAME, DENOISE_SHA256, DENOISE_URL, DEPTH_FILENAME, DEPTH_SHA256, DEPTH_URL,
    ENCODER_FILENAME, ENCODER_SHA256, ENCODER_URL, LAMA_FILENAME, LAMA_SHA256, LAMA_URL,
    SKYSEG_FILENAME, SKYSEG_SHA256, SKYSEG_URL, SamModels, U2NETP_FILENAME, U2NETP_SHA256,
    U2NETP_URL, download_and_verify_model, download_model, ensure_onnx_runtime, get_models_dir,
};

pub async fn get_or_init_sam_models(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<SamModels>> {
    if let Some(sam) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| s.sam_models.clone())
    {
        return Ok(sam);
    }

    let _guard = ai_init_lock.lock().await;
    if let Some(sam) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| s.sam_models.clone())
    {
        return Ok(sam);
    }

    let models_dir = get_models_dir(app_handle)?;
    ensure_onnx_runtime(app_handle, &models_dir).await?;
    download_and_verify_model(
        app_handle,
        &models_dir,
        ENCODER_FILENAME,
        ENCODER_URL,
        ENCODER_SHA256,
        "SAM Encoder",
    )
    .await?;
    download_and_verify_model(
        app_handle,
        &models_dir,
        DECODER_FILENAME,
        DECODER_URL,
        DECODER_SHA256,
        "SAM Decoder",
    )
    .await?;

    let _ = ort::init().with_name("AI-SAM").commit();
    let sam_encoder = Session::builder()?.commit_from_file(models_dir.join(ENCODER_FILENAME))?;
    let sam_decoder = Session::builder()?.commit_from_file(models_dir.join(DECODER_FILENAME))?;
    crate::register_exit_handler();

    let sam = Arc::new(SamModels {
        sam_encoder: Mutex::new(sam_encoder),
        sam_decoder: Mutex::new(sam_decoder),
    });
    let mut lock = ai_state_mutex.lock().unwrap();
    lock.get_or_insert_with(AiState::default).sam_models = Some(sam.clone());
    Ok(sam)
}

#[allow(clippy::too_many_arguments)]
async fn get_or_init_single_session(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
    filename: &str,
    url: &str,
    sha256: &str,
    display_name: &str,
    get_slot: fn(&AiState) -> &Option<Arc<Mutex<Session>>>,
    set_slot: fn(&mut AiState, Arc<Mutex<Session>>),
) -> Result<Arc<Mutex<Session>>> {
    if let Some(session) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| get_slot(s).clone())
    {
        return Ok(session);
    }

    let _guard = ai_init_lock.lock().await;
    if let Some(session) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| get_slot(s).clone())
    {
        return Ok(session);
    }

    let models_dir = get_models_dir(app_handle)?;
    ensure_onnx_runtime(app_handle, &models_dir).await?;
    download_and_verify_model(app_handle, &models_dir, filename, url, sha256, display_name).await?;

    let _ = ort::init().with_name("AI").commit();
    let session = Arc::new(Mutex::new(
        Session::builder()?.commit_from_file(models_dir.join(filename))?,
    ));
    crate::register_exit_handler();

    let mut lock = ai_state_mutex.lock().unwrap();
    set_slot(lock.get_or_insert_with(AiState::default), session.clone());
    Ok(session)
}

pub async fn get_or_init_u2netp_model(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<Mutex<Session>>> {
    get_or_init_single_session(
        app_handle,
        ai_state_mutex,
        ai_init_lock,
        U2NETP_FILENAME,
        U2NETP_URL,
        U2NETP_SHA256,
        "Foreground Model",
        |s| &s.u2netp_model,
        |s, m| s.u2netp_model = Some(m),
    )
    .await
}

pub async fn get_or_init_sky_seg_model(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<Mutex<Session>>> {
    get_or_init_single_session(
        app_handle,
        ai_state_mutex,
        ai_init_lock,
        SKYSEG_FILENAME,
        SKYSEG_URL,
        SKYSEG_SHA256,
        "Sky Model",
        |s| &s.sky_seg_model,
        |s, m| s.sky_seg_model = Some(m),
    )
    .await
}

pub async fn get_or_init_depth_model(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<Mutex<Session>>> {
    get_or_init_single_session(
        app_handle,
        ai_state_mutex,
        ai_init_lock,
        DEPTH_FILENAME,
        DEPTH_URL,
        DEPTH_SHA256,
        "Depth Model",
        |s| &s.depth_model,
        |s, m| s.depth_model = Some(m),
    )
    .await
}

pub async fn get_or_init_denoise_model(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<Mutex<Session>>> {
    if let Some(denoise_model) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.denoise_model.clone())
    {
        return Ok(denoise_model);
    }

    let _guard = ai_init_lock.lock().await;

    if let Some(denoise_model) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.denoise_model.clone())
    {
        return Ok(denoise_model);
    }

    let models_dir = get_models_dir(app_handle)?;
    ensure_onnx_runtime(app_handle, &models_dir).await?;
    download_and_verify_model(
        app_handle,
        &models_dir,
        DENOISE_FILENAME,
        DENOISE_URL,
        DENOISE_SHA256,
        "NIND Denoise Model",
    )
    .await?;

    let _ = ort::init().with_name("AI-Denoise").commit();
    let model_path = models_dir.join(DENOISE_FILENAME);
    let session = Session::builder()?.commit_from_file(model_path)?;
    let denoise_model = Arc::new(Mutex::new(session));

    crate::register_exit_handler();

    let mut ai_state_lock = ai_state_mutex.lock().unwrap();
    ai_state_lock
        .get_or_insert_with(AiState::default)
        .denoise_model = Some(denoise_model.clone());

    Ok(denoise_model)
}

pub async fn get_or_init_clip_models(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<ClipModels>> {
    if let Some(clip_models) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.clip_models.clone())
    {
        return Ok(clip_models);
    }

    let _guard = ai_init_lock.lock().await;

    if let Some(clip_models) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.clip_models.clone())
    {
        return Ok(clip_models);
    }

    let models_dir = get_models_dir(app_handle)?;
    ensure_onnx_runtime(app_handle, &models_dir).await?;

    download_and_verify_model(
        app_handle,
        &models_dir,
        CLIP_MODEL_FILENAME,
        CLIP_MODEL_URL,
        CLIP_MODEL_SHA256,
        "CLIP Model",
    )
    .await?;

    let clip_tokenizer_path = models_dir.join(CLIP_TOKENIZER_FILENAME);
    if !clip_tokenizer_path.exists() {
        let _ = app_handle.emit("ai-model-download-start", "CLIP Tokenizer");
        let download_result = download_model(CLIP_TOKENIZER_URL, &clip_tokenizer_path).await;
        let _ = app_handle.emit("ai-model-download-finish", "CLIP Tokenizer");
        download_result?;
    }

    let _ = ort::init().with_name("AI-Tagging").commit();
    let clip_model_path = models_dir.join(CLIP_MODEL_FILENAME);
    let model = Mutex::new(Session::builder()?.commit_from_file(clip_model_path)?);
    let tokenizer =
        Tokenizer::from_file(clip_tokenizer_path).map_err(|e| anyhow::anyhow!(e.to_string()))?;

    crate::register_exit_handler();

    let clip_models = Arc::new(ClipModels { model, tokenizer });

    let mut ai_state_lock = ai_state_mutex.lock().unwrap();
    ai_state_lock
        .get_or_insert_with(AiState::default)
        .clip_models = Some(clip_models.clone());

    Ok(clip_models)
}

pub async fn get_or_init_lama_model(
    app_handle: &tauri::AppHandle,
    ai_state_mutex: &Mutex<Option<AiState>>,
    ai_init_lock: &TokioMutex<()>,
) -> Result<Arc<Mutex<Session>>> {
    if let Some(lama_model) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.lama_model.clone())
    {
        return Ok(lama_model);
    }

    let _guard = ai_init_lock.lock().await;

    if let Some(lama_model) = ai_state_mutex
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|state| state.lama_model.clone())
    {
        return Ok(lama_model);
    }

    let models_dir = get_models_dir(app_handle)?;
    ensure_onnx_runtime(app_handle, &models_dir).await?;
    download_and_verify_model(
        app_handle,
        &models_dir,
        LAMA_FILENAME,
        LAMA_URL,
        LAMA_SHA256,
        "Inpainting Model",
    )
    .await?;

    let _ = ort::init().with_name("AI-Inpainting").commit();
    let model_path = models_dir.join(LAMA_FILENAME);
    let session = Session::builder()?.commit_from_file(model_path)?;
    let lama_model = Arc::new(Mutex::new(session));

    crate::register_exit_handler();

    let mut ai_state_lock = ai_state_mutex.lock().unwrap();
    ai_state_lock
        .get_or_insert_with(AiState::default)
        .lama_model = Some(lama_model.clone());

    Ok(lama_model)
}
