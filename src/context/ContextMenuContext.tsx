import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useRef, useState, FC } from 'react';
import { createPortal } from 'react-dom';
import { AnimatePresence, motion } from 'framer-motion';
import { Check, ChevronRight } from 'lucide-react';
import { Option as AppOption, OPTION_SEPARATOR } from '../components/ui/AppProperties';
import clsx from 'clsx';

interface ContextMenuProviderProps {
  children: any;
}

interface Option extends AppOption {
  customComponent?: FC<any>;
  customProps?: any;
}

interface MenuItemProps {
  hideContextMenu(): void;
  path: number[];
  option: Option;
}

interface ContextMenuAppearance {
  ariaLabel?: string;
  compact?: boolean;
}

interface SubMenuProps {
  cancelCloseSubmenu(): void;
  closeSubmenu(path: number[]): void;
  focusOnOpen: boolean;
  hideContextMenu(): void;
  options: Array<Option>;
  parentRef: any;
  parentPath: number[];
}

const ContextMenuContext = createContext('dark');
const FOCUSABLE_MENU_ITEM = 'button[role^="menuitem"]:not(:disabled)';

export const useContextMenu = (): any => {
  return useContext(ContextMenuContext);
};

function SubMenu({
  cancelCloseSubmenu,
  closeSubmenu,
  focusOnOpen,
  hideContextMenu,
  options,
  parentRef,
  parentPath,
}: SubMenuProps) {
  const { openSubmenu, menuState } = useContextMenu();
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [style, setStyle] = useState<any>({ opacity: 0 });
  const [safeAreaPath, setSafeAreaPath] = useState<string | null>(null);

  const customOption = options.length === 1 && options[0].customComponent ? options[0] : null;
  const CustomComponent = customOption?.customComponent;
  const isInteractiveSubmenu = Boolean(customOption);

  useLayoutEffect(() => {
    if (parentRef?.current && menuRef?.current) {
      const parentRect = parentRef.current.getBoundingClientRect();
      const menuEl = menuRef.current;

      const subMenuWidth = menuEl?.offsetWidth || 256;
      const subMenuHeight = menuEl?.offsetHeight || 100;

      if (subMenuWidth === 0 || subMenuHeight === 0) {
        return;
      }

      let top = parentRect.top;
      let left = parentRect.right - 4;

      if (left + subMenuWidth > window.innerWidth) {
        left = parentRect.left - subMenuWidth + 4;
      }
      if (left < 0) {
        left = 5;
      }

      if (top + subMenuHeight > window.innerHeight) {
        top = window.innerHeight - subMenuHeight - 5;
      }
      if (top < 0) {
        top = 5;
      }

      setStyle({ top: `${top}px`, left: `${left}px`, opacity: 1 });

      const isRightSide = left >= parentRect.right - 10;
      let path = '';

      if (isRightSide) {
        path = `
          M ${parentRect.right} ${parentRect.top}
          L ${left} ${top}
          L ${left} ${top + subMenuHeight}
          L ${parentRect.right} ${parentRect.bottom}
          Z
        `;
      } else {
        path = `
          M ${parentRect.left} ${parentRect.top}
          L ${left + subMenuWidth} ${top}
          L ${left + subMenuWidth} ${top + subMenuHeight}
          L ${parentRect.left} ${parentRect.bottom}
          Z
        `;
      }
      setSafeAreaPath(path);
    }
  }, [parentRef, options]);

  useLayoutEffect(() => {
    if (focusOnOpen) {
      menuRef.current?.querySelector<HTMLButtonElement>(FOCUSABLE_MENU_ITEM)?.focus({ preventScroll: true });
    }
  }, [focusOnOpen]);

  const menuMarkup = (
    <>
      {safeAreaPath && (
        <svg
          className="fixed top-0 left-0 w-full h-full pointer-events-none z-100"
          style={{ width: '100vw', height: '100vh' }}
        >
          <path
            d={safeAreaPath}
            fill="transparent"
            className="pointer-events-auto cursor-default"
            onMouseEnter={cancelCloseSubmenu}
          />
        </svg>
      )}

      <motion.div
        animate={{ opacity: 1, scale: 1 }}
        className="fixed z-101"
        exit={{ opacity: 0, scale: 0.95 }}
        initial={{ opacity: 0, scale: 0.95 }}
        onContextMenu={(e: any) => e.preventDefault()}
        onKeyDown={(event) => {
          if (!focusOnOpen || event.key !== 'ArrowLeft') return;
          event.preventDefault();
          event.stopPropagation();
          const parent = parentPath.slice(0, -1);
          openSubmenu(parent.length > 0 ? parent : null);
          parentRef.current?.focus({ preventScroll: true });
        }}
        onMouseEnter={cancelCloseSubmenu}
        onMouseLeave={() => {
          if (!isInteractiveSubmenu) {
            closeSubmenu(parentPath);
          }
        }}
        ref={menuRef}
        style={style}
        transition={{ duration: 0.1, ease: 'easeOut' }}
      >
        <div
          className={clsx(
            !CustomComponent && 'ui-popover-surface w-56 p-1.5',
            menuState.compact && 'ui-select-compact',
          )}
          role="menu"
        >
          {CustomComponent && customOption ? (
            <CustomComponent {...customOption.customProps} hideContextMenu={hideContextMenu} />
          ) : (
            options.map((option: any, index: number) => (
              <MenuItem hideContextMenu={hideContextMenu} key={index} option={option} path={[...parentPath, index]} />
            ))
          )}
        </div>
      </motion.div>
    </>
  );

  return createPortal(menuMarkup, document.body);
}

function MenuItem({ option, path, hideContextMenu }: MenuItemProps) {
  const { activeSubmenu, openSubmenu, closeSubmenu, cancelCloseSubmenu, menuState } = useContextMenu();
  const [focusSubmenu, setFocusSubmenu] = useState(false);
  const itemRef = useRef(null);
  const hoverTimeoutRef = useRef<any>(null);
  const hasInteractiveSubmenu = Boolean(option.submenu?.length === 1 && option.submenu[0].customComponent);

  const isSubmenuOpen =
    option.submenu &&
    activeSubmenu &&
    activeSubmenu.length >= path.length &&
    path.every((val, i) => val === activeSubmenu[i]);

  const handleMouseEnter = () => {
    setFocusSubmenu(false);
    cancelCloseSubmenu();
    hoverTimeoutRef.current = setTimeout(() => {
      if (option.disabled) {
        const parentPath = path.slice(0, -1);
        openSubmenu(parentPath.length > 0 ? parentPath : null);
        return;
      }
      if (option.submenu) {
        openSubmenu(path);
      } else {
        const parentPath = path.slice(0, -1);
        openSubmenu(parentPath.length > 0 ? parentPath : null);
      }
    }, 150);
  };

  const handleMouseLeave = () => {
    if (hoverTimeoutRef.current) {
      clearTimeout(hoverTimeoutRef.current);
    }

    if (option.submenu && !option.disabled && !hasInteractiveSubmenu) {
      closeSubmenu(path);
    }
  };

  if (option.type === OPTION_SEPARATOR) {
    return <div className="mx-1 my-1 h-px bg-text-secondary/20" />;
  }

  return (
    <div onMouseEnter={handleMouseEnter} onMouseLeave={handleMouseLeave} className="relative">
      <button
        aria-checked={option.checked}
        aria-expanded={option.submenu ? Boolean(isSubmenuOpen) : undefined}
        aria-haspopup={option.submenu ? 'menu' : undefined}
        className={`
          ui-menu-item flex min-h-8 w-full items-center justify-between gap-2 rounded-sm px-2.5 py-1.5 text-left
          transition-colors duration-150
          ${option.isDestructive ? 'text-status-error hover:bg-status-error/20' : 'text-text-primary hover:bg-bg-primary'}
          ${option.disabled ? 'text-text-secondary bg-transparent cursor-not-allowed' : ''}
        `}
        disabled={option.disabled}
        onClick={() => {
          if (!option.disabled && !option.submenu && option.onClick) {
            option.onClick();
            hideContextMenu();
          }
          if (!option.disabled && option.submenu && hasInteractiveSubmenu) {
            openSubmenu(path);
          }
        }}
        onKeyDown={(event) => {
          if (!menuState.focusAnchor || option.disabled || !option.submenu) return;
          if (event.key !== 'ArrowRight' && event.key !== 'Enter' && event.key !== ' ') return;
          event.preventDefault();
          event.stopPropagation();
          setFocusSubmenu(true);
          openSubmenu(path);
        }}
        onMouseDown={(event) => {
          if (event.button !== 2) return;
          event.preventDefault();
          event.stopPropagation();
          if (!option.disabled && !option.submenu && option.onRightClick) {
            option.onRightClick();
            hideContextMenu();
          }
        }}
        ref={itemRef}
        role={option.checked === undefined ? 'menuitem' : 'menuitemradio'}
      >
        <div className="flex min-w-0 items-center gap-2">
          {option.checked !== undefined && (
            <Check
              aria-hidden="true"
              size={14}
              className={clsx('shrink-0 text-accent', !option.checked && 'invisible')}
            />
          )}
          {option.color && <div className="w-3 h-3 rounded-full" style={{ backgroundColor: option.color }}></div>}
          {option.icon && <option.icon size={16} />}
          <span className="truncate">{option.label}</span>
        </div>
        {option.submenu && <ChevronRight size={16} />}
      </button>

      <AnimatePresence>
        {isSubmenuOpen && (
          <SubMenu
            cancelCloseSubmenu={cancelCloseSubmenu}
            closeSubmenu={closeSubmenu}
            focusOnOpen={focusSubmenu}
            hideContextMenu={hideContextMenu}
            options={option.submenu}
            parentRef={itemRef}
            parentPath={path}
          />
        )}
      </AnimatePresence>
    </div>
  );
}

function ContextMenu() {
  const { menuState, hideContextMenu, menuRef, menuId } = useContextMenu();
  const { isVisible, x, y, options, focusAnchor, ariaLabel, compact } = menuState;

  useLayoutEffect(() => {
    const menu = menuRef.current as HTMLDivElement | null;
    if (!isVisible || !menu) return;

    const positionMenu = () => {
      const inset = 8;
      const maxLeft = window.innerWidth - menu.offsetWidth - inset;
      const maxTop = window.innerHeight - menu.offsetHeight - inset;
      menu.style.left = `${Math.max(inset, Math.min(x, maxLeft))}px`;
      menu.style.top = `${Math.max(inset, Math.min(y, maxTop))}px`;
    };
    positionMenu();
    window.addEventListener('resize', positionMenu);

    if (focusAnchor) {
      const selected = menu.querySelector<HTMLButtonElement>(
        'button[role="menuitemradio"][aria-checked="true"]:not(:disabled)',
      );
      const item = selected ?? menu.querySelector<HTMLButtonElement>(FOCUSABLE_MENU_ITEM);
      item?.focus({ preventScroll: true });
      item?.scrollIntoView({ block: 'nearest' });
    }
    return () => window.removeEventListener('resize', positionMenu);
  }, [isVisible, focusAnchor, menuId, menuRef, x, y]);

  return createPortal(
    <AnimatePresence>
      {isVisible && (
        <motion.div
          animate={{ opacity: 1, scale: 1 }}
          className="fixed z-50"
          exit={{ opacity: 0, scale: 0.95 }}
          initial={{ opacity: 0, scale: 0.95 }}
          key={menuId}
          onContextMenu={(e: any) => e.preventDefault()}
          onKeyDown={(event) => {
            if (!focusAnchor) return;
            if (event.key === 'Tab') {
              hideContextMenu();
              return;
            }
            if (event.key !== 'Escape') event.stopPropagation();
            if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
            if (!(event.target instanceof HTMLElement)) return;
            const menu = event.target.closest('[role="menu"]');
            if (!menu) return;
            const items = Array.from(menu.querySelectorAll<HTMLButtonElement>(FOCUSABLE_MENU_ITEM));
            if (items.length === 0) return;
            const index = items.indexOf(event.target as HTMLButtonElement);
            const direction = event.key === 'ArrowDown' ? 1 : -1;
            const nextIndex =
              event.key === 'Home'
                ? 0
                : event.key === 'End'
                  ? items.length - 1
                  : (index + direction + items.length) % items.length;
            event.preventDefault();
            event.stopPropagation();
            items[nextIndex].focus();
          }}
          ref={menuRef}
          style={{ top: y, left: x }}
          transition={{ duration: 0.1, ease: 'easeOut' }}
        >
          <div
            aria-label={ariaLabel}
            className={clsx(
              'ui-popover-surface max-h-[calc(100dvh-16px)] max-w-[calc(100vw-16px)] overflow-y-auto p-1.5',
              compact ? 'ui-select-compact w-48' : 'w-64',
            )}
            role="menu"
          >
            {options.map((option: any, index: number) => (
              <MenuItem hideContextMenu={hideContextMenu} key={index} option={option} path={[index]} />
            ))}
          </div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

export function ContextMenuProvider({ children }: ContextMenuProviderProps) {
  const [menuState, setMenuState] = useState<any>({ isVisible: false, x: 0, y: 0, options: [] });
  const [activeSubmenu, setActiveSubmenu] = useState<number[] | null>(null);
  const [menuId, setMenuId] = useState<number>(0);
  const menuRef = useRef<any>(null);
  const submenuTimeoutRef = useRef<any>(null);
  const focusAnchorRef = useRef<HTMLElement | null>(null);

  const showContextMenu = useCallback(
    (x: number, y: number, options: Array<Option>, focusAnchor?: HTMLElement, appearance?: ContextMenuAppearance) => {
      focusAnchorRef.current = focusAnchor ?? null;
      setMenuState({ ...appearance, isVisible: true, x, y, options, focusAnchor });
      setMenuId((id) => id + 1);
      setActiveSubmenu(null);
    },
    [],
  );

  const hideContextMenu = useCallback(() => {
    const anchor = focusAnchorRef.current;
    focusAnchorRef.current = null;
    if (anchor?.isConnected && document.activeElement?.closest('[role="menu"]')) anchor.focus({ preventScroll: true });
    setMenuState((prev: any) => ({ ...prev, isVisible: false }));
    setActiveSubmenu(null);
  }, []);

  const openSubmenu = useCallback((path: number[] | null) => {
    clearTimeout(submenuTimeoutRef.current);
    setActiveSubmenu(path);
  }, []);

  const closeSubmenu = useCallback((path: number[]) => {
    submenuTimeoutRef.current = setTimeout(() => {
      setActiveSubmenu((currentActivePath) => {
        if (currentActivePath && currentActivePath.join('-').startsWith(path.join('-'))) {
          const parentPath = path.slice(0, -1);
          return parentPath.length > 0 ? parentPath : null;
        }
        return currentActivePath;
      });
    }, 200);
  }, []);

  const cancelCloseSubmenu = useCallback(() => {
    clearTimeout(submenuTimeoutRef.current);
  }, []);

  useEffect(() => {
    const handleClickOutside = (event: any) => {
      const menuElements = document.querySelectorAll('[role="menu"]');
      let isClickInside = false;
      menuElements.forEach((menuEl) => {
        if (menuEl.contains(event.target)) {
          isClickInside = true;
        }
      });

      if (!isClickInside) {
        hideContextMenu();
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (focusAnchorRef.current) {
          event.preventDefault();
          event.stopPropagation();
        }
        hideContextMenu();
      }
    };

    const handleScroll = (event: Event) => {
      if (!(event.target instanceof Element) || !event.target.closest('[role="menu"]')) hideContextMenu();
    };

    if (menuState.isVisible) {
      document.addEventListener('mousedown', handleClickOutside);
      window.addEventListener('scroll', handleScroll, true);
      document.addEventListener('keydown', handleKeyDown);
    }

    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
      window.removeEventListener('scroll', handleScroll, true);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [menuState.isVisible, hideContextMenu]);

  const value: any = {
    activeSubmenu,
    cancelCloseSubmenu,
    closeSubmenu,
    hideContextMenu,
    menuId,
    menuRef,
    menuState,
    openSubmenu,
    showContextMenu,
  };

  return (
    <ContextMenuContext.Provider value={value}>
      {children}
      <ContextMenu />
    </ContextMenuContext.Provider>
  );
}
