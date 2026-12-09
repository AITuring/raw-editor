import { open } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import React, { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowDown, ArrowUp, ChevronDown, Eye, EyeOff, ImageOff, Plus, Trash2, Upload, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { AnimatePresence, motion } from 'framer-motion';
import { useContextMenu } from '../../context/ContextMenuContext';
import { message } from './messageApi';
import Slider from './Slider';
import { useEditorStore } from '../../store/useEditorStore';
import { useSettingsStore } from '../../store/useSettingsStore';

interface LutEntry {
  name: string;
  path: string;
}

interface LutPreview {
  path: string;
  thumb: string | null;
}

export interface LutLayerItem {
  id: string;
  path: string;
  name: string;
  intensity: number;
  enabled: boolean;
}

interface LUTControlProps {
  lutPath: string | null;
  lutName: string | null;
  lutIntensity: number;
  lutLayers?: LutLayerItem[];
  onLutSelect: (path: string) => void;
  onLutLayersChange?: (layers: LutLayerItem[]) => void;
  onLutHover?: (path: string | null) => void;
  onIntensityChange: (intensity: number) => void;
  onClear: () => void;
  onDragStateChange?: (isDragging: boolean) => void;
}

const PREVIEW_SIZE = 112;

export default function LUTControl({
  lutPath,
  lutName,
  lutIntensity,
  lutLayers = [],
  onLutSelect,
  onLutLayersChange,
  onLutHover,
  onIntensityChange,
  onClear,
  onDragStateChange,
}: LUTControlProps) {
  const { t } = useTranslation();
  const { showContextMenu } = useContextMenu();
  const selectedImagePath = useEditorStore((state) => state.selectedImage?.path ?? null);
  const isImageReady = useEditorStore((state) => state.selectedImage?.isReady ?? false);

  const [isExpanded, setIsExpanded] = useState(false);
  const [entries, setEntries] = useState<LutEntry[]>([]);
  const [previews, setPreviews] = useState<Record<string, string | null>>({});
  const [isLoadingPreviews, setIsLoadingPreviews] = useState(false);
  const previewCache = useRef<Map<string, Record<string, string | null>>>(new Map());

  const handleContextMenu = (event: React.MouseEvent, entry: LutEntry) => {
    event.preventDefault();
    event.stopPropagation();

    showContextMenu(event.clientX, event.clientY, [
      {
        label: t('ui.lut.removeLut'),
        icon: Trash2,
        isDestructive: true,
        onClick: async () => {
          try {
            const updatedList = await invoke<LutEntry[]>('remove_lut', { path: entry.path });
            setEntries(updatedList);
            setPreviews((prev) => {
              const next = { ...prev };
              delete next[entry.path];
              return next;
            });
            previewCache.current.clear();
            if (entry.path === lutPath) {
              onClear();
            }
          } catch (err) {
            console.error('Failed to remove LUT:', err);
          }
        },
      },
    ]);
  };

  const refreshList = useCallback(async () => {
    try {
      const list = await invoke<LutEntry[]>('list_luts');
      setEntries(list);
    } catch (err) {
      console.error('Failed to list LUTs:', err);
    }
  }, []);

  useEffect(() => {
    refreshList();
  }, [refreshList]);

  useEffect(() => {
    if (!isExpanded || !selectedImagePath || !isImageReady || entries.length === 0) {
      return;
    }
    const cacheKey = `${selectedImagePath}|${entries.map((entry) => entry.path).join(',')}`;
    const cached = previewCache.current.get(cacheKey);
    if (cached) {
      setPreviews(cached);
      return;
    }

    let isActive = true;
    setIsLoadingPreviews(true);
    invoke<LutPreview[]>('generate_lut_previews', {
      lutPaths: entries.map((entry) => entry.path),
      size: PREVIEW_SIZE,
    })
      .then((results) => {
        if (!isActive) return;
        const map: Record<string, string | null> = {};
        results.forEach((result) => {
          map[result.path] = result.thumb;
        });
        previewCache.current.set(cacheKey, map);
        setPreviews(map);
      })
      .catch((err) => console.error('Failed to generate LUT previews:', err))
      .finally(() => {
        if (isActive) setIsLoadingPreviews(false);
      });
    return () => {
      isActive = false;
    };
  }, [isExpanded, selectedImagePath, isImageReady, entries]);

  const handleImport = async () => {
    try {
      const { osPlatform } = useSettingsStore.getState();
      const isAndroid = osPlatform === 'android';

      const selected = await open({
        multiple: true,
        filters: isAndroid ? [] : [{ name: t('ui.lut.filterLabel'), extensions: ['cube', '3dl', 'CUBE', '3DL'] }],
      });
      const sourcePaths = Array.isArray(selected) ? selected : selected ? [selected] : [];
      if (sourcePaths.length === 0) return;

      let validPaths = sourcePaths;
      if (isAndroid) {
        const resolvedNames = await Promise.all(
          sourcePaths.map(async (path) => {
            try {
              return await invoke<string>('resolve_android_content_uri_name', { uriStr: path });
            } catch (e) {
              console.error('Failed to resolve Android URI:', e);
              return path;
            }
          }),
        );
        const allowedExtensions = new Set(['cube', '3dl']);
        validPaths = sourcePaths.filter((_, index) => {
          const resolvedName = resolvedNames[index];
          const ext = resolvedName.split('.').pop()?.toLowerCase() || '';
          if (!allowedExtensions.has(ext)) {
            console.warn(`Skipping unsupported file: ${resolvedName}`);
            return false;
          }
          return true;
        });
        if (validPaths.length === 0) {
          message.error(t('ui.lut.importFailed'));
          return;
        }
      }

      const list = await invoke<LutEntry[]>('import_luts', { sourcePaths: validPaths });
      previewCache.current.clear();
      setEntries(list);
      setPreviews({});
    } catch (err) {
      console.error('Failed to import LUTs:', err);
      message.error(t('ui.lut.importFailed'));
    }
  };

  const activeLayers: LutLayerItem[] =
    lutLayers.length > 0
      ? lutLayers
      : lutPath && lutName
        ? [{ id: 'primary', path: lutPath, name: lutName, intensity: lutIntensity, enabled: true }]
        : [];

  const handleSwatchClick = (path: string) => {
    onLutHover?.(null);
    if (onLutLayersChange) {
      const entry = entries.find((item) => item.path === path);
      const displayName = entry?.name || path.split(/[\\/]/).pop() || path;
      const existingIdx = activeLayers.findIndex((layer) => layer.path === path);
      if (existingIdx >= 0) {
        const next = activeLayers.filter((_, idx) => idx !== existingIdx);
        onLutLayersChange(next);
        return;
      }
      if (activeLayers.length < 3) {
        const next: LutLayerItem[] = [
          ...activeLayers,
          { id: `lut-${Date.now()}-${activeLayers.length}`, path, name: displayName, intensity: 100, enabled: true },
        ];
        onLutLayersChange(next);
        return;
      }
      const next = [...activeLayers];
      next[next.length - 1] = {
        ...next[next.length - 1],
        path,
        name: displayName,
        enabled: true,
      };
      onLutLayersChange(next);
      return;
    }
    if (path === lutPath) {
      onClear();
    } else {
      onLutSelect(path);
    }
  };

  return (
    <div className="mb-2">
      <div className="flex justify-between items-center">
        <span className="text-sm font-medium text-text-secondary select-none">{t('ui.lut.label')}</span>
        <div className="flex items-center gap-1">
          {lutName && (
            <button
              onClick={onClear}
              className="flex items-center justify-center p-0.5 rounded-full bg-bg-tertiary hover:bg-surface text-text-secondary hover:text-text-primary transition-colors"
              data-tooltip={t('ui.lut.clearLut')}
            >
              <X size={14} />
            </button>
          )}
          <button
            onClick={() => setIsExpanded((value) => !value)}
            className="ui-button ui-button--secondary ui-button--sm min-w-0"
            data-tooltip={lutName || t('ui.lut.selectLutFile')}
          >
            <span className="truncate max-w-35 text-right">{lutName || t('ui.lut.select')}</span>
            <ChevronDown size={16} className={`transition-transform duration-200 ${isExpanded ? 'rotate-180' : ''}`} />
          </button>
        </div>
      </div>

      <AnimatePresence initial={false}>
        {isExpanded && (
          <motion.div
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: 'auto', opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.25, ease: 'easeInOut' }}
            className="overflow-hidden"
          >
            <div className="mt-2 pb-1">
              {entries.length === 0 ? (
                <button onClick={handleImport} className="ui-choice-button w-full">
                  <Upload size={16} />
                  {t('ui.lut.import')}
                </button>
              ) : (
                <div className="grid grid-cols-3 gap-2">
                  {entries.map((entry) => {
                    const thumb = previews[entry.path];
                    const isSelected = entry.path === lutPath;
                    return (
          <button
            aria-pressed={isSelected}
            key={entry.path}
                        onMouseEnter={() => onLutHover?.(entry.path)}
                        onMouseLeave={() => onLutHover?.(null)}
                        onClick={() => handleSwatchClick(entry.path)}
                        onContextMenu={(e) => handleContextMenu(e, entry)}
            className="ui-surface-button relative aspect-square overflow-hidden rounded-md bg-bg-tertiary transition-colors"
                        data-tooltip={entry.name}
                      >
                        {isLoadingPreviews && thumb === undefined ? (
                          <div className="w-full h-full animate-pulse bg-surface" />
                        ) : thumb ? (
                          <img src={thumb} alt={entry.name} className="w-full h-full object-cover" draggable={false} />
                        ) : (
                          <div className="w-full h-full flex items-center justify-center text-text-secondary">
                            <ImageOff size={18} />
                          </div>
                        )}
                        <span className="absolute inset-x-0 bottom-0 px-1 py-0.5 text-[10px] text-white bg-black/50 truncate text-left">
                          {entry.name}
                        </span>
                      </button>
                    );
                  })}
        <button
          onClick={handleImport}
          className="ui-surface-button flex aspect-square items-center justify-center rounded-md bg-bg-tertiary text-text-secondary transition-colors duration-150 hover:text-text-primary"
                    data-tooltip={t('ui.lut.import')}
                  >
                    <Upload size={20} />
                  </button>
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      <AnimatePresence initial={false}>
        {activeLayers.length > 0 && (
          <motion.div
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: 'auto', opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.2, ease: 'easeInOut' }}
            className="overflow-hidden"
          >
            <div className="mt-2 space-y-2">
              {onLutLayersChange ? (
                <>
                  {activeLayers.map((layer, index) => (
                    <div
                      className="rounded-md bg-bg-secondary/60 px-2 py-1.5 space-y-1.5"
                      key={layer.id}
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-[11px] font-medium text-text-primary truncate">
                          {`${index + 1}. ${layer.name}`}
                        </span>
                        <div className="flex items-center gap-0.5 shrink-0">
                          <button
                            aria-label={t('ui.lut.toggleLayer')}
                            className="ui-icon-button !p-0.5"
                            onClick={() => {
                              const next = activeLayers.map((item, idx) =>
                                idx === index ? { ...item, enabled: !item.enabled } : item,
                              );
                              onLutLayersChange(next);
                            }}
                            type="button"
                          >
                            {layer.enabled ? <Eye size={12} /> : <EyeOff size={12} />}
                          </button>
                          {index > 0 && (
                            <button
                              aria-label={t('ui.lut.moveUp')}
                              className="ui-icon-button !p-0.5"
                              onClick={() => {
                                const next = [...activeLayers];
                                [next[index - 1], next[index]] = [next[index], next[index - 1]];
                                onLutLayersChange(next);
                              }}
                              type="button"
                            >
                              <ArrowUp size={12} />
                            </button>
                          )}
                          {index < activeLayers.length - 1 && (
                            <button
                              aria-label={t('ui.lut.moveDown')}
                              className="ui-icon-button !p-0.5"
                              onClick={() => {
                                const next = [...activeLayers];
                                [next[index], next[index + 1]] = [next[index + 1], next[index]];
                                onLutLayersChange(next);
                              }}
                              type="button"
                            >
                              <ArrowDown size={12} />
                            </button>
                          )}
                          <button
                            aria-label={t('ui.lut.removeLayer')}
                            className="ui-icon-button !p-0.5"
                            onClick={() => {
                              const next = activeLayers.filter((_, idx) => idx !== index);
                              onLutLayersChange(next);
                            }}
                            type="button"
                          >
                            <X size={12} />
                          </button>
                        </div>
                      </div>
                      {layer.enabled && (
                        <Slider
                          label={t('ui.lut.intensity')}
                          min={0}
                          max={100}
                          step={1}
                          value={layer.intensity}
                          defaultValue={100}
                          onChange={(e) => {
                            const val = Number(e.target.value);
                            const next = activeLayers.map((item, idx) =>
                              idx === index ? { ...item, intensity: val } : item,
                            );
                            onLutLayersChange(next);
                          }}
                          onDragStateChange={onDragStateChange}
                          fillOrigin="min"
                        />
                      )}
                    </div>
                  ))}
                  {activeLayers.length < 3 && (
                    <button
                      className="ui-choice-button w-full text-xs py-1"
                      onClick={() => setIsExpanded(true)}
                      type="button"
                    >
                      <Plus size={13} />
                      <span>{t('ui.lut.addLayer', { current: activeLayers.length })}</span>
                    </button>
                  )}
                </>
              ) : (
                <Slider
                  label={t('ui.lut.intensity')}
                  min={0}
                  max={100}
                  step={1}
                  value={lutIntensity}
                  defaultValue={100}
                  onChange={(e) => onIntensityChange(Number(e.target.value))}
                  onDragStateChange={onDragStateChange}
                  fillOrigin="min"
                />
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
