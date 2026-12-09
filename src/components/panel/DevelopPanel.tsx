import { useId } from 'react';
import { motion, useReducedMotion } from 'framer-motion';
import { Crop, Eraser, Info, Layers, PanelRightClose, PanelRightOpen, SlidersHorizontal, Sun, SwatchBook, type LucideIcon } from 'lucide-react';
import clsx from 'clsx';
import { useTranslation } from 'react-i18next';

import { useUIStore } from '../../store/useUIStore';
import { useEditorStore } from '../../store/useEditorStore';
import { Panel } from '../ui/AppProperties';
import DevelopHistogram from './DevelopHistogram';

interface DevelopPanelProps {
  activePanel: Panel | null;
  isResizing: boolean;
  onPanelSelect(panel: Panel): void;
  onTogglePanel?(): void;
  onWidthChange(event: React.PointerEvent<HTMLDivElement>): void;
  renderPanel(panel: Panel): React.ReactNode;
  stacked?: boolean;
  width: number;
}

interface ToolDefinition {
  icon: LucideIcon;
  panel: Panel;
  titleKey: string;
}

const PRIMARY_TOOLS: ToolDefinition[] = [
  { panel: Panel.Adjustments, icon: SlidersHorizontal, titleKey: 'editor.switcher.tooltips.adjust' },
  { panel: Panel.Presets, icon: SwatchBook, titleKey: 'editor.switcher.tooltips.presets' },
];

const CANVAS_TOOLS: ToolDefinition[] = [
  { panel: Panel.Crop, icon: Crop, titleKey: 'editor.switcher.tooltips.crop' },
  { panel: Panel.Ai, icon: Eraser, titleKey: 'editor.switcher.tooltips.inpaint' },
  { panel: Panel.Masks, icon: Layers, titleKey: 'editor.switcher.tooltips.masks' },
];

const INFO_TOOL = { panel: Panel.Metadata, icon: Info, titleKey: 'editor.switcher.tooltips.info' };

function DevelopToolButton({
  activePanel,
  definition,
  onSelect,
}: {
  activePanel: Panel | null;
  definition: ToolDefinition;
  onSelect(panel: Panel): void;
}) {
  const { t } = useTranslation();
  const Icon = definition.icon;
  const isActive = activePanel === definition.panel;
  const label = t(definition.titleKey as never) as string;

  return (
    <button
      aria-label={label}
      aria-pressed={isActive}
      className={clsx('develop-tool-button', isActive && 'is-active')}
      data-tooltip={label}
      onClick={() => onSelect(definition.panel)}
      type="button"
    >
      <Icon aria-hidden="true" size={17} strokeWidth={1.7} />
      <span className="develop-tool-label">{label}</span>
    </button>
  );
}

export default function DevelopPanel({
  activePanel,
  isResizing,
  onPanelSelect,
  onTogglePanel,
  onWidthChange,
  renderPanel,
  stacked = false,
  width,
}: DevelopPanelProps) {
  const { t } = useTranslation();
  const panelContentId = useId();
  const isFullScreen = useUIStore((state) => state.isFullScreen);
  const isInstantTransition = useUIStore((state) => state.isInstantTransition);
  const isImageReady = useEditorStore((state) => state.selectedImage?.isReady ?? false);
  const prefersReducedMotion = useReducedMotion();
  const isCollapsed = width < 200;
  const renderedPanel =
    activePanel === Panel.Metadata || [...PRIMARY_TOOLS, ...CANVAS_TOOLS].some((item) => item.panel === activePanel)
      ? (activePanel ?? Panel.Adjustments)
      : Panel.Adjustments;
  const showsHistogram = renderedPanel !== Panel.Metadata;
  const panelToggleLabel = t(isCollapsed ? 'editor.toolbar.expandPanel' : 'editor.toolbar.collapsePanel');
  const PanelToggleIcon = isCollapsed ? PanelRightOpen : PanelRightClose;
  const animatePanel = !isInstantTransition && !isResizing && !prefersReducedMotion;

  return (
    <aside
      aria-label={t('editor.adjustments.title')}
      className={clsx(
        'develop-panel-shell',
        isCollapsed && 'is-collapsed',
        stacked && 'is-stacked',
        isFullScreen && 'is-hidden',
        animatePanel && 'is-animated',
      )}
      inert={isFullScreen}
      style={{ width: stacked ? undefined : isFullScreen ? 0 : isCollapsed ? undefined : width }}
    >
      {!stacked && <div aria-hidden="true" className="develop-panel-resizer" onPointerDown={onWidthChange} />}

      <div className="develop-panel-content" id={panelContentId} inert={isCollapsed}>
        <div hidden={!showsHistogram}>
          <DevelopHistogram
            compact={renderedPanel !== Panel.Adjustments || stacked}
            showSampler={renderedPanel === Panel.Adjustments}
          />
        </div>
        <div className="relative min-h-0 flex-1 overflow-hidden">
          <motion.div
            animate={{ opacity: 1 }}
            className="absolute inset-0 overflow-hidden"
            initial={animatePanel ? { opacity: 0.6 } : false}
            key={renderedPanel}
            transition={{ duration: 0.12, ease: [0.22, 1, 0.36, 1] }}
          >
            {renderPanel(renderedPanel)}
          </motion.div>
        </div>
      </div>

      <nav aria-label={t('editor.toolbar.tools')} className="develop-tool-rail">
        {[PRIMARY_TOOLS, CANVAS_TOOLS].map((tools) => (
          <div className="develop-tool-group" key={tools[0].panel}>
            {tools.map((definition) => (
              <DevelopToolButton
                activePanel={renderedPanel}
                definition={definition}
                key={definition.panel}
                onSelect={onPanelSelect}
              />
            ))}
          </div>
        ))}
        <div className="develop-tool-group develop-tool-group-secondary">
          <DevelopToolButton activePanel={renderedPanel} definition={INFO_TOOL} onSelect={onPanelSelect} />
        </div>
        <div className="develop-tool-group develop-tool-group-utilities">
          <button
            aria-label={t('brightnessTool.open')}
            className="develop-tool-button"
            data-tooltip={t('brightnessTool.open')}
            disabled={!isImageReady}
            onClick={() => useUIStore.getState().setUI({ activeView: 'brightness-tool' })}
            type="button"
          >
            <Sun aria-hidden="true" size={17} strokeWidth={1.7} />
            <span className="develop-tool-label">{t('brightnessTool.railLabel')}</span>
          </button>
          {onTogglePanel && (
            <button
              aria-controls={panelContentId}
              aria-expanded={!isCollapsed}
              aria-label={panelToggleLabel}
              className="develop-tool-button develop-tool-panel-toggle"
              data-tooltip={panelToggleLabel}
              onClick={onTogglePanel}
              type="button"
            >
              <PanelToggleIcon aria-hidden="true" size={16} strokeWidth={1.7} />
            </button>
          )}
        </div>
      </nav>
    </aside>
  );
}
