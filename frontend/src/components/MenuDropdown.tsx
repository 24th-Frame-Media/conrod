import { useState, useRef, useEffect, useLayoutEffect, ReactNode } from 'react';
import { Icon } from './basics';
import { placeAnchoredMenu } from '../lib/anchoredMenu.mjs';
import { t } from '../lib/i18n.mjs';

export type ActionMenuItem = {
  id: string;
  label: string;
  hint?: string;
  badge?: string | number;
  disabled?: boolean;
  danger?: boolean;
  highlight?: boolean;
  onClick: () => void;
};

export type DividerMenuItem = { type: 'divider' };
export type HeaderMenuItem = { type: 'header'; label: string };
/** A short muted sentence between groups; not pressable. */
export type NoteMenuItem = { type: 'note'; text: string };
export type CheckboxMenuItem = {
  type: 'checkbox';
  id: string;
  label: string;
  hint?: string;
  checked: boolean;
  /** Draw a radio: one choice of a group. */
  radio?: boolean;
  onChange: (checked: boolean) => void;
};

export type MenuItem = ActionMenuItem | DividerMenuItem | HeaderMenuItem | NoteMenuItem | CheckboxMenuItem;

export type SplitAction = {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  title?: string;
};

type Props = {
  label?: ReactNode;
  title?: string;
  variant?: 'primary' | 'ghost' | 'secondary';
  splitAction?: SplitAction;
  items: MenuItem[];
  align?: 'left' | 'right';
  className?: string;
  /** A split button is filled by default; pass false for the quiet outlined one. */
  primary?: boolean;
};

export function MenuDropdown({
  label,
  title,
  variant = 'ghost',
  splitAction,
  items,
  align = 'right',
  className = '',
  primary = true,
}: Props) {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  /* The action menu is long (identify/export/reprocessing groups). Static
     `top: calc(100% + 6px)` pushed it off the bottom of the window; place it
     against the viewport and re-place on resize and on any scroll. */
  useLayoutEffect(() => {
    if (!open || !containerRef.current || !popoverRef.current) return;
    const place = () => placeAnchoredMenu(containerRef.current!, popoverRef.current!, align === 'right' ? 'right' : 'left');
    place();
    window.addEventListener('resize', place);
    document.addEventListener('scroll', place, true);
    return () => {
      window.removeEventListener('resize', place);
      document.removeEventListener('scroll', place, true);
    };
  }, [open, align]);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (e: MouseEvent | TouchEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        // Close only the menu: the same Esc must not also leave the loupe or
        // clear a multi-select behind it.
        e.stopPropagation();
        setOpen(false);
      }
    };

    document.addEventListener('mousedown', handlePointerDown);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handlePointerDown);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [open]);

  const toggle = () => setOpen((prev) => !prev);

  return (
    <div ref={containerRef} className={`menu-dropdown ${className}`}>
      {splitAction ? (
        <div className="split-button">
          <button
            type="button"
            className={`${primary ? 'primary' : 'ghost'} split-main`}
            title={splitAction.title ? t(splitAction.title) : undefined}
            disabled={splitAction.disabled}
            onClick={splitAction.onClick}
          >
            {t(splitAction.label)}
          </button>
          <button
            type="button"
            className={`${primary ? 'primary' : 'ghost'} split-toggle ${open ? 'active' : ''}`}
            aria-haspopup="true"
            aria-expanded={open}
            title={title ? t(title) : t('More actions')}
            onClick={toggle}
          >
            <Icon name="chevron" size={14} />
          </button>
        </div>
      ) : (
        <button
          type="button"
          className={`${variant} menu-trigger ${open ? 'active' : ''}`}
          aria-haspopup="true"
          aria-expanded={open}
          title={title}
          onClick={toggle}
        >
          {label}
          <span className="menu-caret"><Icon name="chevron" size={14} /></span>
        </button>
      )}

      {open && (
        <div className={`menu-popover align-${align}`} role="menu" ref={popoverRef}>
          {items.map((item, idx) => {
            if ('type' in item) {
              if (item.type === 'divider') {
                return <div key={`div-${idx}`} className="menu-divider" role="separator" />;
              }
              if (item.type === 'header') {
                return (
                  <div key={`hdr-${idx}`} className="menu-header">
                    {t(item.label)}
                  </div>
                );
              }
              if (item.type === 'note') {
                return <p key={`note-${idx}`} className="menu-note">{t(item.text)}</p>;
              }
              if (item.type === 'checkbox') {
                return (
                  <label key={item.id} className="menu-checkbox-item">
                    <input
                      type={item.radio ? 'radio' : 'checkbox'}
                      checked={item.checked}
                      onChange={(e) => item.onChange(e.target.checked)}
                    />
                    <div className="menu-item-text">
                      <span className="menu-item-title">{t(item.label)}</span>
                      {item.hint && <small className="menu-item-hint">{t(item.hint)}</small>}
                    </div>
                  </label>
                );
              }
            }

            const actionItem = item as ActionMenuItem;
            return (
              <button
                key={actionItem.id}
                type="button"
                role="menuitem"
                disabled={actionItem.disabled}
                className={`menu-item ${actionItem.danger ? 'danger' : ''} ${actionItem.highlight ? 'highlight' : ''}`}
                onClick={() => {
                  setOpen(false);
                  actionItem.onClick();
                }}
              >
                <div className="menu-item-text">
                  <span className="menu-item-title">{t(actionItem.label)}</span>
                  {actionItem.hint && <small className="menu-item-hint">{t(actionItem.hint)}</small>}
                </div>
                {actionItem.badge != null && (
                  <span className="menu-item-badge">{actionItem.badge}</span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
