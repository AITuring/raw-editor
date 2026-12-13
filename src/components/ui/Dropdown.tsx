import { useState, useEffect, useId, useRef, useMemo } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { Check, ChevronDown } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useAnchoredPopover } from '../../hooks/useAnchoredPopover';
import Input from './Input';
import clsx from 'clsx';

export interface OptionItem<T extends React.Key> {
  description?: string;
  disabled?: boolean;
  label: string;
  value: T;
}

interface DropdownProps<T extends React.Key> {
  ariaLabel?: string;
  className?: string;
  focusOptionsOnOpen?: boolean;
  id?: string;
  listClassName?: string;
  onChange: (value: T) => void;
  onOptionHover?: (value: T | null) => void;
  options: Array<OptionItem<T>>;
  placeholder?: string;
  searchPlaceholder?: string;
  value: T | null;
  disabled?: boolean;
  triggerClassName?: string;
}

const Dropdown = <T extends React.Key>({
  ariaLabel,
  className = '',
  focusOptionsOnOpen = false,
  id,
  listClassName,
  onChange,
  onOptionHover,
  options,
  placeholder,
  searchPlaceholder,
  value,
  disabled = false,
  triggerClassName = '',
}: DropdownProps<T>) => {
  const { t } = useTranslation();
  const emptyLabel = placeholder ?? t('ui.dropdown.placeholder');
  const filterLabel = searchPlaceholder ?? t('ui.dropdown.filter');
  const [isOpen, setIsOpen] = useState(false);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popupRef = useAnchoredPopover(isOpen, triggerRef, setIsOpen);
  const listRef = useRef<HTMLDivElement>(null);
  const focusOnOpen = useRef<'selected' | 'first' | 'last' | null>(null);
  const listId = useId();
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [searchTerm, setSearchTerm] = useState('');
  const [showSearch, setShowSearch] = useState(false);
  const selectedOption = options.find((opt) => opt.value === value) || null;

  useEffect(() => {
    const handleClickOutside = (event: MouseEvent) => {
      if (dropdownRef.current && !dropdownRef.current.contains(event.target as Node)) {
        setIsOpen(false);
      }
    };
    document.addEventListener('mousedown', handleClickOutside);
    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
    };
  }, []);

  const selectedDuringOpenRef = useRef(false);

  useEffect(() => {
    if (!isOpen) {
      setSearchTerm('');
      setShowSearch(false);
      if (!selectedDuringOpenRef.current) {
        onOptionHover?.(null);
      }
      selectedDuringOpenRef.current = false;
    }
  }, [isOpen, onOptionHover]);

  const handleSelect = (option: OptionItem<T>) => {
    selectedDuringOpenRef.current = true;
    triggerRef.current?.focus();
    onChange(option.value);
    setIsOpen(false);
  };

  const filteredOptions = useMemo(() => {
    if (!searchTerm) return options;
    return options.filter((opt) => opt.label.toLowerCase().includes(searchTerm.toLowerCase()));
  }, [options, searchTerm]);

  const getOptionButtons = () =>
    Array.from(listRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]:not(:disabled)') ?? []);

  useEffect(() => {
    if (!isOpen || !focusOnOpen.current) return;
    const options = getOptionButtons();
    const mode = focusOnOpen.current;
    focusOnOpen.current = null;
    const selected =
      mode === 'selected' ? options.find((option) => option.getAttribute('aria-selected') === 'true') : null;
    (selected ?? options[mode === 'last' ? options.length - 1 : 0])?.focus();
  }, [isOpen]);

  const handleContainerKeyDown = (event: React.KeyboardEvent) => {
    if (event.nativeEvent.isComposing) {
      event.stopPropagation();
      return;
    }

    if (event.key === 'Escape' && isOpen) {
      event.stopPropagation();
      event.preventDefault();
      triggerRef.current?.focus();
      setIsOpen(false);
      return;
    }

    const isInSearch = event.target === searchInputRef.current;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.stopPropagation();
      event.preventDefault();
      const isDown = event.key === 'ArrowDown';
      if (!isOpen) {
        if (disabled) return;
        focusOnOpen.current = isDown ? 'first' : 'last';
        setIsOpen(true);
        return;
      }

      const options = getOptionButtons();
      if (options.length === 0) return;
      const index = options.indexOf(document.activeElement as HTMLButtonElement);
      const next =
        index < 0 ? (isDown ? 0 : options.length - 1) : (index + (isDown ? 1 : -1) + options.length) % options.length;
      options[next]?.focus();
      return;
    }

    if (event.key === 'Enter' || event.key === ' ') {
      event.stopPropagation();
      if (event.key === 'Enter' && isInSearch && filteredOptions.length === 1 && !filteredOptions[0].disabled) {
        event.preventDefault();
        handleSelect(filteredOptions[0]);
      }
      return;
    }

    if (disabled || isInSearch || event.metaKey || event.ctrlKey || event.altKey || event.key.length !== 1) return;
    event.stopPropagation();
    event.preventDefault();
    setIsOpen(true);
    setShowSearch(true);
    setSearchTerm((previous) => previous + event.key);
  };

  return (
    <div
      className={`relative ${className}`}
      ref={dropdownRef}
      onKeyDown={handleContainerKeyDown}
      onBlur={(event) => {
        if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) setIsOpen(false);
      }}
    >
      <button
        aria-controls={isOpen ? listId : undefined}
        aria-description={selectedOption?.description}
        aria-label={ariaLabel}
        aria-expanded={isOpen}
        aria-haspopup="listbox"
        disabled={disabled}
        id={id}
        className={clsx('ui-select-trigger', triggerClassName)}
        data-tooltip={selectedOption?.description}
        onClick={(event) => {
          if (!isOpen && (focusOptionsOnOpen || event.detail === 0)) focusOnOpen.current = 'selected';
          setIsOpen(!isOpen);
        }}
        ref={triggerRef}
        type="button"
      >
        <span className={clsx('ui-select-label', !selectedOption && 'font-normal text-text-secondary')}>
          {selectedOption ? selectedOption.label : emptyLabel}
        </span>
        <ChevronDown
          className={clsx('shrink-0 text-text-secondary transition-transform duration-200', isOpen && 'rotate-180')}
          size={16}
        />
      </button>

      <AnimatePresence>
        {isOpen && (
          <motion.div
            animate={{ opacity: 1, scale: 1 }}
            className="ui-anchored-popover"
            popover="manual"
            ref={popupRef}
            exit={{ opacity: 0, scale: 0.95 }}
            initial={{ opacity: 0, scale: 0.95 }}
            transition={{ duration: 0.1, ease: 'easeOut' }}
          >
            <div
              aria-label={ariaLabel ?? selectedOption?.label ?? emptyLabel}
              aria-orientation="vertical"
              className={clsx('ui-popover-surface overflow-y-auto', listClassName ?? 'max-h-80 p-1.5')}
              id={listId}
              onMouseLeave={() => onOptionHover?.(null)}
              ref={listRef}
              role="listbox"
            >
              {showSearch && (
                <Input
                  ref={searchInputRef}
                  value={searchTerm}
                  onChange={(e) => setSearchTerm(e.target.value)}
                  aria-label={filterLabel}
                  placeholder={filterLabel}
                  autoFocus={true}
                  className="ui-select-search mb-2"
                />
              )}

              {filteredOptions.length === 0 && (
                <div className="ui-select-empty text-text-secondary text-center p-2" role="status">
                  {t('ui.dropdown.noResults')}
                </div>
              )}
              {filteredOptions.map((option: OptionItem<T>) => {
                const isSelected = value === option.value;
                return (
                  <button
                    key={option.value}
                    aria-description={option.description}
                    data-tooltip={option.description}
                    disabled={option.disabled}
                    onClick={() => handleSelect(option)}
                    onFocus={() => onOptionHover?.(option.value)}
                    onMouseEnter={() => onOptionHover?.(option.disabled ? null : option.value)}
                    className={clsx('ui-select-option', isSelected && 'is-selected', option.disabled && 'opacity-40')}
                    role="option"
                    aria-selected={isSelected}
                    tabIndex={-1}
                    type="button"
                  >
                    <span className="min-w-0 wrap-anywhere">{option.label}</span>
                    {isSelected && <Check size={16} className="shrink-0" />}
                  </button>
                );
              })}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
};

export default Dropdown;
