import { useState } from 'react';
import { formatDate, showsEnglishNotesNotice, type WhatsNewEntry } from '../lib/whatsNew.mjs';
import { Icon, type IconName } from './basics';
import { Sheet } from './Sheet';
import { t } from '../lib/i18n.mjs';
import { useLocale } from '../state/useLocale';

type Props = {
  visible: boolean;
  fresh: WhatsNewEntry[];
  earlier: WhatsNewEntry[];
  onClose: () => void;
};

const SECTION_ICON: Record<string, IconName> = { New: 'plus', Improved: 'sliders', Fixed: 'check' };

function EntryBlock({ entry }: { entry: WhatsNewEntry }) {
  const date = formatDate(entry.date);
  const long = Boolean(entry.points?.length) || entry.sections.reduce((n, section) => n + section.items.length, 0) > 5;
  const sections = entry.sections.map((section) => (
    <div className={`whatsnew-section whatsnew-${section.title.toLowerCase()}`} key={section.title}>
      <h4><Icon name={SECTION_ICON[section.title] ?? 'check'} size={13} />{section.title}</h4>
      <ul>{section.items.map((item) => <li key={item}>{item}</li>)}</ul>
    </div>
  ));
  return (
    <article className="whatsnew-entry selectable">
      <header className="whatsnew-entry-head">
        <h3>v{entry.version}</h3>
        {date && <span className="muted small">{date}</span>}
      </header>
      {entry.points && entry.points.length > 0
        ? <ul className="whatsnew-points">{entry.points.map((line) => <li key={line}>{line}</li>)}</ul>
        : entry.highlights && <p className="lede whatsnew-highlights">{entry.highlights}</p>}
      {entry.sections.length > 0 && (long
        ? <details className="whatsnew-full"><summary>{t("Full release notes")}</summary>{sections}</details>
        : sections)}
    </article>
  );
}

/** Newest release first, since the version last opened: Settings → "What's new" reopens it any time. */
export function WhatsNewSheet({ visible, fresh, earlier, onClose }: Props) {
  const [showEarlier, setShowEarlier] = useState(false);
  const locale = useLocale();
  if (!visible) return null;
  return (
    <Sheet label={t("What's new")} className="whatsnew-sheet" onClose={onClose}>
          <button type="button" className="close-x" aria-label={t("Close")} onClick={onClose}><Icon name="x" /></button>
          <h2 className="selectable">{t("What's new")}</h2>
          <p className="lede selectable">{t("The highlights since you last opened Conrod.")}</p>
          {showsEnglishNotesNotice(locale) && (
            <p className="muted small whatsnew-lang-note">{t("Release notes are in English.")}</p>
          )}

          <div className="whatsnew-list">
            {fresh.map((entry) => <EntryBlock key={entry.version} entry={entry} />)}
          </div>

          {earlier.length > 0 && (
            <details className="whatsnew-earlier" open={showEarlier} onToggle={(e) => setShowEarlier(e.currentTarget.open)}>
              <summary>{t("Earlier releases (")}{earlier.length})</summary>
              <div className="whatsnew-list">
                {earlier.map((entry) => <EntryBlock key={entry.version} entry={entry} />)}
              </div>
            </details>
          )}

          <div className="modal-actions" style={{ display: 'flex', justifyContent: 'flex-end', gap: 10, marginTop: 18 }}>
            <button type="button" className="primary" onClick={onClose}>{t("Got it")}</button>
          </div>
        </Sheet>
  );
}
