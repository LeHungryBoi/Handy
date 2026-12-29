import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import { X } from "lucide-react";
import { commands, type PasteboardEntry } from "@/bindings";
import "./Pasteboard.css";

const REFRESH_EVENT = "pasteboard-refresh";

const formatTime = (timestamp: number): string =>
  new Date(timestamp * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });

const Pasteboard: React.FC = () => {
  const { t } = useTranslation();
  const [entries, setEntries] = useState<PasteboardEntry[]>([]);
  const [selected, setSelected] = useState(0);
  const listRef = useRef<HTMLDivElement | null>(null);

  const load = useCallback(async () => {
    try {
      const entries = await commands.pasteboardList();
      setEntries(entries);
      setSelected(0);
    } catch (error) {
      console.error("Failed to load the pasteboard:", error);
    }
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen(REFRESH_EVENT, () => {
      load();
    });
    window.addEventListener("focus", load);
    return () => {
      unlisten.then((stop) => stop()).catch(console.error);
      window.removeEventListener("focus", load);
    };
  }, [load]);

  const choose = useCallback((id: number) => {
    commands.pasteboardPaste(id).catch(console.error);
  }, []);

  const close = useCallback(() => {
    commands.pasteboardHide().catch(console.error);
  }, []);

  const activeIndex =
    entries.length === 0 ? -1 : Math.min(selected, entries.length - 1);

  const handleKey = useCallback(
    (key: string) => {
      if (key === "Escape") {
        close();
      } else if (key === "ArrowDown" && entries.length > 0) {
        setSelected((index) => Math.min(index + 1, entries.length - 1));
      } else if (key === "ArrowUp" && entries.length > 0) {
        setSelected((index) => Math.max(index - 1, 0));
      } else if (key === "Enter" && activeIndex >= 0) {
        choose(entries[activeIndex].id);
      }
    },
    [activeIndex, choose, close, entries],
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key === "Escape" ||
        event.key === "ArrowDown" ||
        event.key === "ArrowUp" ||
        event.key === "Enter"
      ) {
        event.preventDefault();
        handleKey(event.key);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    // Windows: the picker is non-activating and never receives window focus,
    // so ↑/↓/Enter/Esc arrive from the capture helper in Rust.
    const unlisten = listen<string>("pasteboard-key", (event) => {
      handleKey(event.payload);
    });
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      unlisten.then((stop) => stop()).catch(console.error);
    };
  }, [handleKey]);

  useEffect(() => {
    const node = listRef.current?.querySelector<HTMLElement>(
      `[data-pb-index="${activeIndex}"]`,
    );
    node?.scrollIntoView({ block: "nearest" });
  }, [activeIndex]);

  return (
    <div className="pb-frame">
      <div className="pb-root">
        <header className="pb-header" data-tauri-drag-region>
          {/* Session lifetime and output routing belong in code comments/design
           * notes, not header chrome (see design.md counter example). */}
          <div className="pb-title" data-tauri-drag-region>
            <span className="pb-title-dot" data-tauri-drag-region />
            <span data-tauri-drag-region>{t("pasteboard.title")}</span>
          </div>
          <button
            type="button"
            className="pb-close"
            onClick={close}
            title={t("common.close")}
            aria-label={t("common.close")}
          >
            <X size={15} strokeWidth={2} />
          </button>
        </header>

        {entries.length === 0 ? (
          <div className="pb-empty">
            <div className="pb-empty-title">{t("pasteboard.emptyTitle")}</div>
            <div className="pb-empty-body">{t("pasteboard.emptyBody")}</div>
          </div>
        ) : (
          <div className="pb-list" ref={listRef} role="listbox">
            {entries.map((entry, index) => (
              <button
                key={entry.id}
                type="button"
                role="option"
                aria-selected={index === activeIndex}
                data-pb-index={index}
                className={`pb-item${index === activeIndex ? " selected" : ""}`}
                onClick={() => choose(entry.id)}
                onMouseEnter={() => setSelected(index)}
              >
                <span className="pb-text">{entry.text}</span>
                <span className="pb-time">{formatTime(entry.timestamp)}</span>
              </button>
            ))}
          </div>
        )}

        <footer className="pb-footer">
          <span className="pb-footer-hint">{t("pasteboard.footer")}</span>
          <span className="pb-footer-keys">{t("pasteboard.esc")}</span>
        </footer>
      </div>
    </div>
  );
};

export default Pasteboard;
