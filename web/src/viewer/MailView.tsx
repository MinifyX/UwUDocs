import { Button, ICONS, Spinner } from "@uwusuite/design";
import { Paperclip } from "lucide-react";
import { useEffect, useState } from "react";
import * as api from "../api";
import { message, saveBlob } from "../ui";
import { EndTools, Toolbar, type Frame } from "./common";

// No scripts, nothing from outside: only the mail's own inline pictures and styles. The frame is
// sandboxed without any allowance on top, so even a script tag the server left in cannot run.
const CSP = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:";
const srcdoc = (html: string) =>
  `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${CSP}">` +
  `<style>html{color-scheme:light}body{margin:16px;font:15px/1.5 system-ui,sans-serif;color:#222;background:#fff;overflow-wrap:anywhere}img{max-width:100%;height:auto}</style></head><body>${html}</body></html>`;

const size = (n: number) => (n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${Math.round(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1).replace(".", ",")} MB`);
const date = (iso: string) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString("de-DE", { dateStyle: "full", timeStyle: "short" });
};

/** A mail: its head, the body (HTML in a locked frame, or the plain text) and the attachments. */
export function MailView({ id, frame, onFail }: { id: string; frame: Frame; onFail: () => void }) {
  const [mail, setMail] = useState<api.Mail | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    api.mail(id).then(
      (m) => live && setMail(m),
      () => live && onFail(),
    );
    return () => {
      live = false;
    };
  }, [id, onFail]);

  async function save(a: api.Mail["attachments"][number]) {
    try {
      saveBlob(new Blob([(await api.mailAttachment(id, a.index)) as Uint8Array<ArrayBuffer>], { type: "application/octet-stream" }), a.name ?? `Anhang ${a.index + 1}`);
    } catch (e) {
      setError(message(e));
    }
  }

  const remote = !!mail?.html && /\bsrc\s*=\s*["']?\s*https?:/i.test(mail.html);
  const rows: [string, string | null][] = mail
    ? [
        ["Von", mail.from],
        ["An", mail.to.join(", ") || null],
        ["Cc", mail.cc.join(", ") || null],
        ["Datum", mail.date ? date(mail.date) : null],
      ]
    : [];
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Toolbar label="Mail">
        <EndTools frame={frame} />
      </Toolbar>
      {!mail ? (
        <div className="grid flex-1 place-items-center p-6 text-center text-muted">{error || <Spinner />}</div>
      ) : (
        <div className="uwu-scroller flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto bg-elevated p-3 sm:p-4">
          <header className="flex flex-col gap-2 rounded-card border border-hairline bg-surface px-4 py-3">
            <h3 className="text-section leading-tight font-bold">{mail.subject || "(kein Betreff)"}</h3>
            <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-meta">
              {rows
                .filter(([, v]) => v)
                .map(([k, v]) => (
                  <div key={k} className="contents">
                    <dt className="text-muted">{k}</dt>
                    <dd className="min-w-0 break-words">{v}</dd>
                  </div>
                ))}
            </dl>
          </header>
          {remote && <p className="rounded-control bg-warning-tint px-3 py-1.5 text-meta text-warning-ink">Externe Bilder blockiert.</p>}
          {error && <p className="text-meta text-danger">{error}</p>}
          {mail.html ? (
            // Fills the space and scrolls on its own: a sandbox without scripts cannot report its height.
            <iframe
              sandbox=""
              srcDoc={srcdoc(mail.html)}
              title={`Inhalt: ${mail.subject ?? "Mail"}`}
              referrerPolicy="no-referrer"
              className="min-h-[24rem] w-full flex-1 rounded-card border border-hairline bg-white"
            />
          ) : (
            <pre className="flex-1 rounded-card border border-hairline bg-white p-4 font-sans text-meta whitespace-pre-wrap text-neutral-800">{mail.text || "Kein Text."}</pre>
          )}
          {mail.attachments.length > 0 && (
            <section aria-labelledby={`att-${id}`} className="rounded-card border border-hairline bg-surface px-4 py-3">
              <h4 id={`att-${id}`} className="mb-1 text-caption font-bold tracking-wide text-muted uppercase">
                Anhänge
              </h4>
              <ul className="flex flex-col">
                {mail.attachments.map((a) => (
                  <li key={a.index} className="flex items-center gap-2 py-1">
                    <Paperclip size={16} aria-hidden="true" className="shrink-0 text-muted" />
                    <span className="min-w-0 flex-1 truncate">{a.name ?? `Anhang ${a.index + 1}`}</span>
                    <span className="shrink-0 text-meta text-muted tabular-nums">{size(a.size)}</span>
                    <Button size="sm" icon={ICONS.download} onClick={() => void save(a)} aria-label={`${a.name ?? `Anhang ${a.index + 1}`} herunterladen`}>
                      <span className="max-sm:sr-only">Laden</span>
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          )}
        </div>
      )}
    </div>
  );
}
