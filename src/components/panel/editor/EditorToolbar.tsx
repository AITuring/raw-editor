import { memo, useEffect, useId, useMemo, useRef, useState } from 'react';
import { ArrowLeft, History, Loader2, Maximize, Redo, Undo } from 'lucide-react';
import clsx from 'clsx';
import { useTranslation } from 'react-i18next';

import { useLibraryStore } from '../../../store/useLibraryStore';
import { useSettingsStore } from '../../../store/useSettingsStore';
import { findGroupVariants, getVariantLabel } from '../../../utils/imageGrouping';
import { GroupingMode, SelectedImage } from '../../ui/AppProperties';

interface EditorToolbarProps {
  adjustmentsHistory: any[];
  adjustmentsHistoryIndex: number;
  canRedo: boolean;
  canUndo: boolean;
  goToAdjustmentsHistoryIndex(index: number): void;
  isAndroid: boolean;
  isLoading: boolean;
  onBackToLibrary(): void;
  onImageSelect?(path: string, event?: any): void;
  onRedo(): void;
  onToggleFullScreen(): void;
  onUndo(): void;
  selectedImage: SelectedImage;
}

const EditorToolbar = memo(
  ({
    adjustmentsHistory,
    adjustmentsHistoryIndex,
    canRedo,
    canUndo,
    goToAdjustmentsHistoryIndex,
    isAndroid,
    isLoading,
    onBackToLibrary,
    onImageSelect,
    onRedo,
    onToggleFullScreen,
    onUndo,
    selectedImage,
  }: EditorToolbarProps) => {
    const { t } = useTranslation();
    const [historyPath, setHistoryPath] = useState<string | null>(null);
    const cameraModel = typeof selectedImage.exif?.Model === 'string' ? selectedImage.exif.Model.trim() : '';
    const dimensions =
      selectedImage.width > 0 && selectedImage.height > 0 ? `${selectedImage.width} × ${selectedImage.height}` : null;
    const captureIdentity = [cameraModel, dimensions].filter(Boolean).join(' · ');
    const isHistoryVisible = historyPath === selectedImage.path && adjustmentsHistory.length > 1;
    const historyContainerRef = useRef<HTMLDivElement>(null);
    const historyButtonRef = useRef<HTMLButtonElement>(null);
    const historyPopoverId = useId();

    const imageList = useLibraryStore((state) => state.imageList);
    const groupingMode: GroupingMode = useSettingsStore((state) => state.appSettings?.grouping) ?? 'off';

    const variantOptions = useMemo(() => {
      if (groupingMode === 'off' || !onImageSelect) return [];
      if (selectedImage.path.includes('?vc=')) return [];

      const variants = findGroupVariants(imageList, selectedImage.group_id);
      if (variants.length < 2) return [];
      return variants.map((variant) => ({ path: variant.path, label: getVariantLabel(variant.path) }));
    }, [groupingMode, imageList, onImageSelect, selectedImage.group_id, selectedImage.path]);

    const imageIdentity = useMemo(() => {
      const [sourcePath, virtualCopyId] = selectedImage.path.split('?vc=');
      return {
        baseName: sourcePath.split(/[\\/]/).pop() || '',
        virtualCopyId,
      };
    }, [selectedImage.path]);

    useEffect(() => {
      if (!isHistoryVisible) return;

      const currentStep = historyContainerRef.current?.querySelector<HTMLButtonElement>('[aria-current="step"]');
      currentStep?.focus({ preventScroll: true });
      currentStep?.scrollIntoView({ block: 'nearest' });

      const handlePointerDown = (event: MouseEvent) => {
        if (!historyContainerRef.current?.contains(event.target as Node)) {
          setHistoryPath(null);
        }
      };

      document.addEventListener('mousedown', handlePointerDown);
      return () => document.removeEventListener('mousedown', handlePointerDown);
    }, [isHistoryVisible]);

    const toggleHistory = (event: React.MouseEvent) => {
      event.preventDefault();
      if (adjustmentsHistory.length > 1) {
        setHistoryPath((path) => (path === selectedImage.path ? null : selectedImage.path));
      }
    };

    return (
      <header className="ui-toolbar editor-command-bar">
        <div className="editor-command-group min-w-0">
          <button
            aria-label={t('editor.toolbar.tooltips.backToLibrary')}
            className="editor-command-button"
            data-bench-id="back-to-library"
            data-tooltip={t('editor.toolbar.tooltips.backToLibrary')}
            onClick={onBackToLibrary}
            type="button"
          >
            <ArrowLeft aria-hidden="true" size={17} strokeWidth={1.8} />
          </button>

          <span aria-hidden="true" className="editor-command-divider" />

          <div className="min-w-0 leading-tight">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-[12px] font-medium text-text-primary">{imageIdentity.baseName}</span>
              {imageIdentity.virtualCopyId && (
                <span className="editor-file-badge">
                  {t('editor.toolbar.vc')}-{imageIdentity.virtualCopyId}
                </span>
              )}
              {isLoading && <Loader2 aria-hidden="true" className="animate-spin text-status-info" size={11} />}
            </div>
            {!isAndroid && captureIdentity && (
              <span className="block truncate text-[10px] tabular-nums text-text-secondary" title={captureIdentity}>
                {captureIdentity}
              </span>
            )}
          </div>
        </div>

        {variantOptions.length > 0 && (
          <div className="editor-variant-switcher">
            {variantOptions.map((variant) => {
              const isActive = variant.path === selectedImage.path;
              return (
                <button
                  aria-pressed={isActive}
                  className={clsx('editor-variant-button', isActive && 'is-active')}
                  disabled={isActive}
                  key={variant.path}
                  onClick={(event) => onImageSelect?.(variant.path, event)}
                  type="button"
                >
                  {variant.label}
                </button>
              );
            })}
          </div>
        )}

        <div className="editor-command-group ml-auto">
          <div
            className="relative flex items-center gap-0.5"
            onKeyDown={(event) => {
              if (isHistoryVisible && event.key === 'Escape') {
                event.stopPropagation();
                setHistoryPath(null);
                historyButtonRef.current?.focus();
              }
            }}
            ref={historyContainerRef}
          >
            <button
              aria-label={t('editor.toolbar.tooltips.undo')}
              className="editor-command-button"
              data-bench-id="undo"
              data-tooltip={t('editor.toolbar.tooltips.undo')}
              disabled={!canUndo}
              onClick={onUndo}
              onContextMenu={toggleHistory}
              type="button"
            >
              <Undo aria-hidden="true" size={16} strokeWidth={1.8} />
            </button>
            <button
              aria-label={t('editor.toolbar.tooltips.redo')}
              className="editor-command-button"
              data-tooltip={t('editor.toolbar.tooltips.redo')}
              disabled={!canRedo}
              onClick={onRedo}
              onContextMenu={toggleHistory}
              type="button"
            >
              <Redo aria-hidden="true" size={16} strokeWidth={1.8} />
            </button>

            <button
              aria-label={t('editor.toolbar.tooltips.history')}
              aria-controls={isHistoryVisible ? historyPopoverId : undefined}
              aria-expanded={isHistoryVisible}
              className={clsx('editor-command-button', isHistoryVisible && 'is-active')}
              data-tooltip={t('editor.toolbar.tooltips.history')}
              disabled={adjustmentsHistory.length <= 1}
              onClick={toggleHistory}
              ref={historyButtonRef}
              type="button"
            >
              <History aria-hidden="true" size={16} strokeWidth={1.8} />
            </button>

            {isHistoryVisible && (
              <div
                aria-label={t('editor.toolbar.tooltips.history')}
                className="editor-history-popover"
                id={historyPopoverId}
                role="group"
              >
                {adjustmentsHistory.map((_, index) => {
                  const isCurrent = index === adjustmentsHistoryIndex;
                  const isFuture = index > adjustmentsHistoryIndex;
                  return (
                    <button
                      aria-current={isCurrent ? 'step' : undefined}
                      className={clsx('editor-history-item', isCurrent && 'is-current', isFuture && 'is-future')}
                      key={index}
                      onClick={() => {
                        goToAdjustmentsHistoryIndex(index);
                        setHistoryPath(null);
                        historyButtonRef.current?.focus();
                      }}
                      type="button"
                    >
                      <span>{t('editor.adjustments.title')}</span>
                      <span className="tabular-nums text-text-secondary">{String(index).padStart(2, '0')}</span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <span aria-hidden="true" className="editor-command-divider" />

          <button
            aria-label={t('editor.toolbar.tooltips.fullscreen')}
            className="editor-command-button"
            data-tooltip={t('editor.toolbar.tooltips.fullscreen')}
            onClick={onToggleFullScreen}
            type="button"
          >
            <Maximize aria-hidden="true" size={16} strokeWidth={1.8} />
          </button>
        </div>
      </header>
    );
  },
);

EditorToolbar.displayName = 'EditorToolbar';

export default EditorToolbar;
