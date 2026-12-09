import { useState, useEffect, useCallback, useMemo, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { DndContext, DragOverlay, PointerSensor, useSensor, useSensors } from '@dnd-kit/core';
import { useTranslation } from 'react-i18next';
import { PresetListType, usePresets, UserPreset } from '../../../hooks/usePresets';
import { useContextMenu } from '../../../context/ContextMenuContext';
import {
  CopyPlus,
  Edit,
  FileDown,
  FileUp,
  FolderPlus,
  Loader2,
  Plus,
  SortAsc,
  Trash2,
  Save,
  Settings2,
} from 'lucide-react';
import { motion, AnimatePresence } from 'framer-motion';
import ConfigurePresetModal from '../../modals/ConfigurePresetModal';
import CreateFolderModal from '../../modals/CreateFolderModal';
import RenameFolderModal from '../../modals/RenameFolderModal';
import Text from '../../ui/Text';
import Slider from '../../ui/Slider';
import { TextColors, TextVariants, TextWeights } from '../../../types/typography';
import { Adjustments, INITIAL_ADJUSTMENTS } from '../../../utils/adjustments';
import { Invokes, OPTION_SEPARATOR, Preset } from '../../ui/AppProperties';
import { useEditorStore } from '../../../store/useEditorStore';
import { useEditorActions } from '../../../hooks/useEditorActions';
import { mixAdjustments } from './PresetsPanel/mixAdjustments';
import { PresetItemDisplay } from './PresetsPanel/PresetItemDisplay';
import {
  FolderItemDisplay,
  DraggablePresetItem,
  DroppableFolderItem,
  RootDroppableArea,
} from './PresetsPanel/DragAndDrop';

interface FolderState {
  isOpen: boolean;
  folder: any;
}

interface ModalState {
  isOpen: boolean;
  preset: Preset | null;
}

const itemVariants = {
  hidden: { opacity: 0, x: -15 },
  visible: (i: number) => ({
    opacity: 1,
    x: 0,
    transition: {
      duration: 0.25,
      delay: i * 0.05,
    },
  }),
  exit: { opacity: 0, x: -15, transition: { duration: 0.2 } },
};

export default function PresetsPanel() {
  const { t } = useTranslation();
  const selectedImage = useEditorStore((s) => s.selectedImage);
  const imageLoadRevision = useEditorStore((s) => s.imageLoadRevision);
  const canGeneratePreviews = selectedImage?.isReady === true && selectedImage.isNativeReady !== false;
  const adjustments = useEditorStore((s) => s.adjustments);
  const setEditor = useEditorStore((s) => s.setEditor);
  const { setAdjustments } = useEditorActions();

  const {
    addFolder,
    addPreset,
    configurePreset,
    deleteItem,
    duplicatePreset,
    exportPresetsToFile,
    importPresetsFromFile,
    importLegacyPresetsFromFile,
    isLoading,
    movePreset,
    overwritePreset,
    presets,
    renameItem,
    reorderItems,
    sortAllPresetsAlphabetically,
  } = usePresets(adjustments);
  const { showContextMenu } = useContextMenu();
  const [previews, setPreviews] = useState<Record<string, string | null>>({});
  const [isGeneratingPreviews, setIsGeneratingPreviews] = useState(false);
  const [configureModalState, setConfigureModalState] = useState<ModalState>({ isOpen: false, preset: null });
  const [isAddFolderModalOpen, setIsAddFolderModalOpen] = useState(false);
  const [renameFolderState, setRenameFolderState] = useState<FolderState>({ isOpen: false, folder: null });
  const [expandedFolders, setExpandedFolders] = useState(new Set<string>());
  const [activeItem, setActiveItem] = useState<any>(null);
  const [folderPreviewsGenerated, setFolderPreviewsGenerated] = useState<Set<string>>(new Set());
  const [deletingItemId, setDeletingItemId] = useState<string | null>(null);

  const [activePresetId, setActivePresetId] = useState<string | null>(null);
  const [presetIntensity, setPresetIntensity] = useState<number>(100);
  const [baseAdjustments, setBaseAdjustments] = useState<Adjustments | null>(null);

  const previewsRef = useRef(previews);
  previewsRef.current = previews;
  const expandedFoldersRef = useRef(expandedFolders);
  expandedFoldersRef.current = expandedFolders;
  const previewQueue = useRef<Array<any>>([]);
  const isProcessingQueue = useRef(false);
  const previewSourceRef = useRef({ path: selectedImage?.path, imageLoadRevision });
  const previewGenerationRef = useRef(0);
  const previewMountedRef = useRef(false);

  const handleDragStateChange = useCallback(
    (isDragging: boolean) => {
      setEditor({ isSliderDragging: isDragging });
    },
    [setEditor],
  );

  useEffect(() => {
    const allPresetIds = new Set();
    presets.forEach((item: UserPreset) => {
      if (item.preset) {
        allPresetIds.add(item.preset.id);
      } else if (item.folder) {
        item.folder.children.forEach((p: Preset) => allPresetIds.add(p.id));
      }
    });

    const currentPreviews = previewsRef.current;
    const previewsToDelete = Object.keys(currentPreviews).filter((id) => !allPresetIds.has(id));

    if (previewsToDelete.length > 0) {
      setPreviews((prev) => {
        const newPreviews = { ...prev };
        previewsToDelete.forEach((id) => {
          const url = newPreviews[id];
          if (url && url.startsWith('blob:')) {
            URL.revokeObjectURL(url);
          }
          delete newPreviews[id];
        });
        return newPreviews;
      });
    }
  }, [presets]);

  useEffect(() => {
    previewMountedRef.current = true;
    return () => {
      previewMountedRef.current = false;
      previewGenerationRef.current += 1;
      Object.values(previewsRef.current).forEach((url) => {
        if (url && url.startsWith('blob:')) {
          URL.revokeObjectURL(url);
        }
      });
      previewQueue.current = [];
    };
  }, []);

  const sensors = useSensors(
    useSensor(PointerSensor, {
      activationConstraint: {
        distance: 10,
      },
    }),
  );

  const allItemsMap = useMemo(() => {
    const map = new Map();
    presets.forEach((item: any) => {
      if (item.preset) {
        map.set(item.preset.id, { type: PresetListType.Preset, data: item.preset });
      } else if (item.folder) {
        map.set(item.folder.id, { type: PresetListType.Folder, data: item.folder });
        item.folder.children.forEach((p: any) => map.set(p.id, { type: PresetListType.Preset, data: p }));
      }
    });
    return map;
  }, [presets]);

  const activePreset: Preset | undefined = activePresetId ? allItemsMap.get(activePresetId)?.data : undefined;

  const itemParentMap = useMemo(() => {
    const map = new Map();
    presets.forEach((item: UserPreset) => {
      if (item.preset) {
        map.set(item.preset.id, null);
      } else if (item.folder) {
        map.set(item.folder.id, null);
        item.folder.children.forEach((p: UserPreset) => {
          if (!item?.folder) {
            return;
          }
          map.set(p.id, item.folder.id);
        });
      }
    });
    return map;
  }, [presets]);

  const processPreviewQueue = useCallback(async () => {
    if (isProcessingQueue.current || previewQueue.current.length === 0) {
      return;
    }

    isProcessingQueue.current = true;
    setIsGeneratingPreviews(true);

    while (previewQueue.current.length > 0) {
      const generation = previewGenerationRef.current;
      const sourcePath = previewSourceRef.current.path;
      if (!sourcePath) break;
      const item = previewQueue.current.shift();
      if (!item) break;
      const { preset, folderId } = item;

      if (folderId && !expandedFoldersRef.current.has(folderId)) {
        continue;
      }

      if (previewsRef.current[preset.id]) {
        continue;
      }

      try {
        const fullPresetAdjustments = { ...INITIAL_ADJUSTMENTS, ...preset.adjustments };
        const imageData: Uint8Array = await invoke(Invokes.GeneratePresetPreview, {
          jsAdjustments: fullPresetAdjustments,
          path: sourcePath,
        });

        if (generation !== previewGenerationRef.current) continue;

        const blob = new Blob([new Uint8Array(imageData)], { type: 'image/jpeg' });
        const url = URL.createObjectURL(blob);
        setPreviews((prev: Record<string, string | null>) => {
          const oldUrl = prev[preset.id];
          if (oldUrl && oldUrl.startsWith('blob:')) {
            URL.revokeObjectURL(oldUrl);
          }
          return { ...prev, [preset.id]: url };
        });
      } catch (error) {
        if (generation !== previewGenerationRef.current) continue;
        const errStr = String(error);
        if (errStr.includes('No original image loaded') || errStr.includes('cancelled')) {
          previewQueue.current = [];
          break;
        }

        console.error(`Failed to generate preview for preset ${preset.name}:`, error);
        setPreviews((prev: Record<string, string | null>) => ({ ...prev, [preset.id]: null }));
      }
    }

    isProcessingQueue.current = false;
    if (previewMountedRef.current) setIsGeneratingPreviews(false);
  }, []);

  const enqueuePreviews = useCallback(
    (presetsToGenerate: Array<UserPreset>, folderId: string | null = null) => {
      const newItems = presetsToGenerate
        .filter((p: any) => p && previewsRef.current[p.id] === undefined && !previewQueue.current.some((item) => item.preset.id === p.id))
        .map((p: UserPreset) => ({ preset: p, folderId }));
      if (newItems.length > 0) {
        previewQueue.current.push(...newItems);
        processPreviewQueue();
      }
    },
    [processPreviewQueue],
  );

  const toggleFolder = (folderId: string) => {
    setExpandedFolders((prev: Set<string>) => {
      const newSet = new Set(prev);
      if (newSet.has(folderId)) {
        newSet.delete(folderId);
      } else {
        newSet.add(folderId);
      }
      return newSet;
    });
  };

  const generateSinglePreview = useCallback(
    async (preset: Preset) => {
      if (!canGeneratePreviews || !selectedImage?.path || !preset) {
        return;
      }

      setIsGeneratingPreviews(true);
      const generation = previewGenerationRef.current;

      try {
        const fullPresetAdjustments: any = { ...INITIAL_ADJUSTMENTS, ...preset.adjustments };
        const imageData: Uint8Array = await invoke(Invokes.GeneratePresetPreview, {
          jsAdjustments: fullPresetAdjustments,
          path: selectedImage.path,
        });

        if (generation !== previewGenerationRef.current) return;

        const blob = new Blob([new Uint8Array(imageData)], { type: 'image/jpeg' });
        const url = URL.createObjectURL(blob);

        setPreviews((prev: Record<string, string | null>) => {
          const oldUrl = prev[preset.id];
          if (oldUrl && oldUrl.startsWith('blob:')) {
            URL.revokeObjectURL(oldUrl);
          }
          return { ...prev, [preset.id]: url };
        });
      } catch (error) {
        const errStr = String(error);
        if (!errStr.includes('No original image loaded') && !errStr.includes('cancelled')) {
          console.error(`Failed to generate preview for preset ${preset.name}:`, error);
          if (generation === previewGenerationRef.current) {
            setPreviews((prev: Record<string, string | null>) => ({ ...prev, [preset.id]: null }));
          }
        }
      } finally {
        if (generation === previewGenerationRef.current && !isProcessingQueue.current) {
          setIsGeneratingPreviews(false);
        }
      }
    },
    [canGeneratePreviews, selectedImage?.path],
  );

  const generateFolderPreviews = useCallback(
    async (folderId: string) => {
      if (!canGeneratePreviews) {
        return;
      }

      const folder = presets.find((item: any) => item.folder && item.folder.id === folderId);
      if (!folder?.folder?.children?.length) {
        return;
      }

      const presetsToGenerate = folder.folder.children.filter((p: Preset) => previewsRef.current[p.id] === undefined);
      if (presetsToGenerate.length > 0) {
        enqueuePreviews(presetsToGenerate, folderId);
      }
      setFolderPreviewsGenerated((prev: Set<string>) => new Set(prev).add(folderId));
    },
    [canGeneratePreviews, presets, enqueuePreviews],
  );

  const generateRootPreviews = useCallback(async () => {
    if (!canGeneratePreviews) {
      return;
    }

    const rootPresets = presets.filter((item: UserPreset) => item.preset).map((item) => item.preset);
    const presetsToGenerate: any = rootPresets.filter((p: any) => previewsRef.current[p.id] === undefined);

    if (presetsToGenerate.length > 0) {
      enqueuePreviews(presetsToGenerate);
    }
  }, [canGeneratePreviews, presets, enqueuePreviews]);

  useEffect(() => {
    const isSourceChanged =
      selectedImage?.path !== previewSourceRef.current.path ||
      imageLoadRevision !== previewSourceRef.current.imageLoadRevision;

    if (isSourceChanged || !canGeneratePreviews) {
      previewGenerationRef.current += 1;
      Object.values(previewsRef.current).forEach((url) => {
        if (url && url.startsWith('blob:')) {
          URL.revokeObjectURL(url);
        }
      });

      previewsRef.current = {};
      previewQueue.current = [];

      setPreviews({});
      setFolderPreviewsGenerated(new Set<string>());

      setActivePresetId(null);
      setBaseAdjustments(null);

      previewSourceRef.current = { path: selectedImage?.path, imageLoadRevision };
      if (!isProcessingQueue.current) setIsGeneratingPreviews(false);
    }

    if (canGeneratePreviews && presets.length > 0) {
      generateRootPreviews();
      expandedFolders.forEach((folderId: string) => {
        generateFolderPreviews(folderId);
      });
    }
  }, [
    canGeneratePreviews,
    selectedImage?.path,
    imageLoadRevision,
    presets.length,
    generateRootPreviews,
    generateFolderPreviews,
    expandedFolders,
  ]);

  const handleApplyPreset = (preset: Preset) => {
    if (activePresetId === preset.id) {
      setActivePresetId(null);
      if (baseAdjustments) {
        setAdjustments(baseAdjustments);
      }
      setBaseAdjustments(null);
      return;
    }

    setBaseAdjustments(adjustments);
    setActivePresetId(preset.id);
    setPresetIntensity(100);

    setAdjustments((prevAdjustments: Adjustments) => ({
      ...prevAdjustments,
      ...preset.adjustments,
    }));
  };

  const handleIntensityChange = useCallback(
    (preset: Preset, intensity: number) => {
      setPresetIntensity(intensity);
      const mixed = mixAdjustments(preset.adjustments, intensity);
      setAdjustments((prev: Adjustments) => ({
        ...prev,
        ...mixed,
      }));
    },
    [setAdjustments],
  );

  const handleSaveConfiguredPreset = async (
    name: string,
    includeMasks: boolean,
    includeCropTransform: boolean,
    presetType: 'tool' | 'style',
  ) => {
    if (configureModalState.preset) {
      const updated = configurePreset(
        configureModalState.preset.id,
        name,
        includeMasks,
        includeCropTransform,
        presetType,
      );
      if (updated) {
        await generateSinglePreview(updated);
      }
    } else {
      const newPreset = addPreset(name, null, includeMasks, includeCropTransform, presetType);
      if (newPreset) {
        await generateSinglePreview(newPreset);
      }
    }
    setConfigureModalState({ isOpen: false, preset: null });
  };

  const handleAddFolder = (name: string) => {
    addFolder(name);
    setIsAddFolderModalOpen(false);
  };

  const handleRenameFolderSave = (newName: string) => {
    if (renameFolderState.folder) {
      renameItem(renameFolderState.folder.id, newName);
    }
    setRenameFolderState({ isOpen: false, folder: null });
  };

  const handleDeleteItem = (id: string | null, isFolder = false) => {
    setDeletingItemId(id);
    if (!id) {
      return;
    }

    setTimeout(() => {
      deleteItem(id);
      if (isFolder) {
        setExpandedFolders((prev: Set<string>) => {
          const newSet = new Set(prev);
          newSet.delete(id);
          return newSet;
        });
        setFolderPreviewsGenerated((prev: Set<string>) => {
          const newSet = new Set(prev);
          newSet.delete(id);
          return newSet;
        });
      }
    }, 300);
  };

  const handleDragStart = (event: any) => {
    setActiveItem(allItemsMap.get(event.active.id) ?? null);
  };

  const handleDragEnd = (event: any) => {
    const { active, over } = event;
    setActiveItem(null);

    const activeId = active.id;
    const activeParentId = itemParentMap.get(activeId);
    const activeType = active.data.current?.type;

    if (!over) {
      if (activeParentId !== null) {
        movePreset(activeId, null, null);
      }
      return;
    }

    if (active.id === over.id) {
      return;
    }

    const overId = over.id;
    const overParentId = itemParentMap.get(overId);
    const overType = over.data.current?.type;

    const targetFolderId = overType === PresetListType.Folder ? overId : overParentId;

    if (activeType === PresetListType.Preset && targetFolderId) {
      if (activeParentId !== targetFolderId) {
        movePreset(activeId, targetFolderId);
        setExpandedFolders((prev: Set<string>) => new Set(prev).add(targetFolderId));
        if (!folderPreviewsGenerated.has(targetFolderId)) {
          generateFolderPreviews(targetFolderId);
        }
      } else {
        reorderItems(activeId, overId);
      }
      return;
    }

    if (activeParentId !== null && !targetFolderId) {
      movePreset(activeId, null, overId);
      return;
    }

    if (activeParentId === null && !targetFolderId) {
      reorderItems(activeId, overId);
      return;
    }
  };

  const handleImportPresets = async () => {
    try {
      const selectedPath = await openDialog({
        filters: [
          { name: t('editor.presets.dialog.allPresetFiles'), extensions: ['rrpreset', 'xmp', 'lrtemplate'] },
          { name: t('editor.presets.dialog.rawEditorPreset'), extensions: ['rrpreset'] },
          { name: t('editor.presets.dialog.legacyPreset'), extensions: ['xmp', 'lrtemplate'] },
        ],
        multiple: false,
        title: t('editor.presets.dialog.importPresetsTitle'),
      });

      if (typeof selectedPath === 'string') {
        const isLegacy =
          selectedPath.toLowerCase().endsWith('.xmp') || selectedPath.toLowerCase().endsWith('.lrtemplate');

        if (isLegacy) {
          await importLegacyPresetsFromFile(selectedPath);
        } else {
          await importPresetsFromFile(selectedPath);
        }

        setFolderPreviewsGenerated(new Set<string>());
        setPreviews({});
      }
    } catch (error) {
      console.error('Failed to import presets:', error);
    }
  };

  const handleExport = async (item: UserPreset) => {
    const isFolder = !!item.folder;
    const name = isFolder ? item.folder?.name : item.preset?.name;
    const itemsToExport = [item];

    try {
      const filePath = await saveDialog({
        defaultPath: `${name}.rrpreset`.replace(/[<>:"/\\|?*]/g, '_'),
        filters: [{ name: t('editor.presets.dialog.presetFile'), extensions: ['rrpreset'] }],
        title: t('editor.presets.dialog.exportTitle', {
          type: isFolder ? t('editor.presets.types.folder') : t('editor.presets.types.preset'),
        }),
      });

      if (filePath) {
        await exportPresetsToFile(itemsToExport, filePath);
      }
    } catch (error) {
      console.error(`Failed to export ${isFolder ? PresetListType.Folder : PresetListType.Preset}:`, error);
    }
  };

  const handleExportAllPresets = async () => {
    if (presets.length === 0) {
      return;
    }
    try {
      const filePath = await saveDialog({
        defaultPath: 'all_presets.rrpreset',
        filters: [{ name: t('editor.presets.dialog.presetFile'), extensions: ['rrpreset'] }],
        title: t('editor.presets.dialog.exportAllTitle'),
      });

      if (filePath) {
        await exportPresetsToFile(presets, filePath);
      }
    } catch (error) {
      console.error('Failed to export all presets:', error);
    }
  };

  const handleContextMenu = (event: any, item: UserPreset) => {
    event.preventDefault();
    event.stopPropagation();

    const isFolder = !!item.folder;
    const data = isFolder ? item.folder : item.preset;

    let options = [];
    if (isFolder) {
      options = [
        {
          icon: Edit,
          label: t('editor.presets.menu.renameFolder'),
          onClick: () => setRenameFolderState({ isOpen: true, folder: data }),
        },
        {
          icon: FileDown,
          label: t('editor.presets.menu.exportFolder'),
          onClick: () => handleExport(item),
        },
        { type: OPTION_SEPARATOR },
        {
          icon: Trash2,
          isDestructive: true,
          label: t('editor.presets.menu.deleteFolder'),
          onClick: () => handleDeleteItem(data?.id ?? null, true),
        },
      ];
    } else {
      options = [
        {
          icon: Save,
          label: t('editor.presets.menu.overwrite'),
          onClick: async () => {
            const updated = overwritePreset(data?.id ?? null);
            if (updated) {
              await generateSinglePreview(updated);
            }
          },
        },
        {
          icon: Settings2,
          label: t('editor.presets.menu.configurePreset'),
          onClick: () => setConfigureModalState({ isOpen: true, preset: data as Preset }),
        },
        { type: OPTION_SEPARATOR },
        {
          icon: CopyPlus,
          label: t('editor.presets.menu.duplicatePreset'),
          onClick: async () => {
            const duplicated = duplicatePreset(data?.id ?? null);
            if (duplicated) {
              await generateSinglePreview(duplicated);
            }
          },
        },
        {
          icon: FileDown,
          label: t('editor.presets.menu.exportPreset'),
          onClick: () => handleExport(item),
        },
        { type: OPTION_SEPARATOR },
        {
          icon: Trash2,
          isDestructive: true,
          label: t('editor.presets.menu.deletePreset'),
          onClick: () => handleDeleteItem(data?.id ?? null, false),
        },
      ];
    }

    showContextMenu(event.clientX, event.clientY, options);
  };

  const handleBackgroundContextMenu = (event: any) => {
    if (!event.currentTarget.contains(event.target)) {
      return;
    }
    event.preventDefault();
    const options = [
      {
        icon: Plus,
        label: t('editor.presets.menu.newPreset'),
        onClick: () => setConfigureModalState({ isOpen: true, preset: null }),
      },
      {
        icon: FolderPlus,
        label: t('editor.presets.menu.newFolder'),
        onClick: () => setIsAddFolderModalOpen(true),
      },
      { type: OPTION_SEPARATOR },
      {
        disabled: presets.length === 0,
        icon: SortAsc,
        label: t('editor.presets.menu.sortAll'),
        onClick: sortAllPresetsAlphabetically,
      },
    ];
    showContextMenu(event.clientX, event.clientY, options);
  };

  const folders = useMemo(() => presets.filter((item: UserPreset) => item.folder), [presets]);
  const rootPresets = useMemo(() => presets.filter((item: UserPreset) => item.preset), [presets]);

  return (
    <DndContext id="presets-panel-dnd" sensors={sensors} onDragStart={handleDragStart} onDragEnd={handleDragEnd}>
      <div className="ui-panel-root">
        <div className="ui-panel-header">
          <Text variant={TextVariants.heading}>{t('editor.presets.title')}</Text>
          <div className="ui-panel-header-actions">
            <button
              aria-label={t('editor.presets.tooltips.import')}
              className="ui-icon-button"
              disabled={isLoading}
              onClick={handleImportPresets}
              type="button"
              data-tooltip={t('editor.presets.tooltips.import')}
            >
              <FileUp size={18} />
            </button>
            <button
              aria-label={t('editor.presets.tooltips.export')}
              className="ui-icon-button"
              disabled={presets.length === 0 || isLoading}
              onClick={handleExportAllPresets}
              type="button"
              data-tooltip={t('editor.presets.tooltips.export')}
            >
              <FileDown size={18} />
            </button>
            <button
              aria-label={t('editor.presets.tooltips.saveNew')}
              className="ui-icon-button"
              disabled={isLoading || !selectedImage?.isReady}
              onClick={() => setConfigureModalState({ isOpen: true, preset: null })}
              type="button"
              data-tooltip={t('editor.presets.tooltips.saveNew')}
            >
              <Plus size={18} />
            </button>
          </div>
        </div>

        <RootDroppableArea onContextMenu={handleBackgroundContextMenu}>
          {!selectedImage ? (
            <div className="flex items-center justify-center h-full">
              <Text
                variant={TextVariants.heading}
                color={TextColors.secondary}
                weight={TextWeights.normal}
                className="text-center"
              >
                {t('editor.ai.noImageSelected')}
              </Text>
            </div>
          ) : isLoading && presets.length === 0 ? (
            <Text
              as="div"
              variant={TextVariants.heading}
              color={TextColors.secondary}
              weight={TextWeights.normal}
              className="text-center mt-4"
            >
              <Loader2 size={14} className="animate-spin inline-block mr-2" /> {t('editor.presets.status.loading')}
            </Text>
          ) : !isLoading && presets.length === 0 ? (
            <div className="text-center text-text-secondary flex flex-col items-center pt-4">
              <Text className="max-w-xs">{t('editor.presets.status.empty')}</Text>
            </div>
          ) : (
            <>
              <AnimatePresence>
                {folders
                  .filter((item: UserPreset) => item.folder?.id !== deletingItemId)
                  .map((item: UserPreset, index: number) => (
                    <motion.div
                      animate="visible"
                      custom={index}
                      exit="exit"
                      initial="hidden"
                      key={item.folder?.id}
                      layout="position"
                      variants={itemVariants}
                    >
                      <DroppableFolderItem
                        folder={item.folder}
                        isExpanded={item.folder?.id ? expandedFolders.has(item.folder?.id) : false}
                        onContextMenu={(e: any) => handleContextMenu(e, item)}
                        onToggle={toggleFolder}
                      >
                        <AnimatePresence>
                          {item.folder?.children
                            .filter((preset: Preset) => preset.id !== deletingItemId)
                            .map((preset: Preset) => (
                              <motion.div
                                exit={{ opacity: 0, x: -15, transition: { duration: 0.2 } }}
                                key={preset.id}
                                layout="position"
                              >
                                <DraggablePresetItem
                                  isGeneratingPreviews={isGeneratingPreviews}
                                  onApply={handleApplyPreset}
                                  onContextMenu={(e: any) => handleContextMenu(e, { preset })}
                                  preset={preset}
                                  previewUrl={previews[preset.id]}
                                  isActive={preset.id === activePresetId}
                                />
                              </motion.div>
                            ))}
                        </AnimatePresence>
                      </DroppableFolderItem>
                    </motion.div>
                  ))}
              </AnimatePresence>
              <AnimatePresence>
                {rootPresets
                  .filter((item: UserPreset) => item.preset?.id !== deletingItemId)
                  .map((item: UserPreset, index: number) => (
                    <motion.div
                      animate="visible"
                      custom={folders.length + index}
                      exit="exit"
                      initial="hidden"
                      key={item.preset?.id}
                      layout="position"
                      variants={itemVariants}
                    >
                      <DraggablePresetItem
                        isGeneratingPreviews={isGeneratingPreviews}
                        onApply={handleApplyPreset}
                        onContextMenu={(e: any) => handleContextMenu(e, item)}
                        preset={item.preset}
                        previewUrl={item.preset?.id ? previews[item.preset.id] : undefined}
                        isActive={item.preset?.id === activePresetId}
                      />
                    </motion.div>
                  ))}
              </AnimatePresence>
            </>
          )}
        </RootDroppableArea>

        {activePreset && canGeneratePreviews && (
          <div className="develop-preset-amount">
            <Text as="div" className="truncate" variant={TextVariants.label}>{activePreset.name}</Text>
            <Slider
              defaultValue={100}
              label={t('editor.presets.amount')}
              max={200}
              min={0}
              onChange={(event) => handleIntensityChange(activePreset, Number(event.target.value))}
              onDragStateChange={handleDragStateChange}
              step={1}
              value={presetIntensity}
            />
          </div>
        )}

        <ConfigurePresetModal
          isOpen={configureModalState.isOpen}
          initialPreset={configureModalState.preset}
          onClose={() => setConfigureModalState({ isOpen: false, preset: null })}
          onSave={handleSaveConfiguredPreset}
        />
        <CreateFolderModal
          isOpen={isAddFolderModalOpen}
          onClose={() => setIsAddFolderModalOpen(false)}
          onSave={handleAddFolder}
        />
        <RenameFolderModal
          currentName={renameFolderState.folder?.name}
          isOpen={renameFolderState.isOpen}
          onClose={() => setRenameFolderState({ isOpen: false, folder: null })}
          onSave={handleRenameFolderSave}
        />
      </div>
      <DragOverlay>
        {activeItem ? (
          activeItem.type === 'preset' ? (
            <PresetItemDisplay
              isGeneratingPreviews={false}
              preset={activeItem.data}
              previewUrl={previews[activeItem.data.id]}
            />
          ) : (
            <FolderItemDisplay folder={activeItem.data} />
          )
        ) : null}
      </DragOverlay>
    </DndContext>
  );
}
