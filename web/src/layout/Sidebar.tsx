import { Badge, ICONS, Icon, UploadButton, Wordmark, useDropTarget } from "@uwusuite/design";
import { Car, Star, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import type * as api from "../api";
import { useWorkspace } from "../context";
import { KIND_DOT, KINDS } from "../model";
import { hasUpdate } from "../dialogs/UpdateDialog";
import type { View } from "../Workspace";

export interface Counts {
  inbox: number;
  due: number;
  all: number;
  important: number;
  photos: number;
  kinds: Map<api.Kind, number>;
}

export interface Upload {
  onFiles: (files: File[]) => void;
  uploading: { name: string; done: number; total: number } | null;
  error: string;
}

const ROW =
  "flex min-h-9 w-full items-center gap-2.5 rounded-xl px-2.5 text-left text-[13.5px] max-md:min-h-11 max-md:text-body hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid aria-[current=page]:bg-pink-tint aria-[current=page]:font-semibold aria-[current=page]:text-pink-ink";

function Row({
  icon,
  lead,
  label,
  current,
  onClick,
  end,
}: {
  icon?: LucideIcon;
  lead?: ReactNode;
  label: string;
  current: boolean;
  onClick: () => void;
  end?: ReactNode;
}) {
  return (
    <li>
      <button type="button" className={ROW} aria-current={current ? "page" : undefined} onClick={onClick}>
        {icon && <Icon icon={icon} size="md" />}
        {lead}
        <span className="flex-1 truncate">{label}</span>
        {end}
      </button>
    </li>
  );
}

const Count = ({ n }: { n: number }) => <span className="text-meta tabular-nums text-muted">{n}</span>;

/** Ablage: views, kinds, areas (also drop targets for dragged documents) and the connections. */
export function Sidebar({
  view,
  onView,
  counts,
  upload,
  onAssign,
  onLink,
  onLogout,
  className = "",
}: {
  view: View;
  onView: (v: View) => void;
  counts: Counts;
  upload: Upload;
  /** Documents dropped on an area. */
  onAssign: (area: string, ids: string[]) => void;
  onLink: (what: "pair" | "revoke" | "immich" | "update") => void;
  onLogout: () => void;
  className?: string;
}) {
  const w = useWorkspace();
  const kinds = (Object.keys(KINDS) as api.Kind[]).filter((k) => counts.kinds.get(k));
  return (
    <nav aria-label="Ablage" className={`flex flex-col gap-1 bg-canvas px-3 py-5 ${className}`}>
      <div className="px-2 pb-4">
        <Wordmark product="Docs" className="text-lg" />
      </div>
      <UploadButton
        multiple
        onFiles={upload.onFiles}
        status={upload.uploading ? "uploading" : upload.error ? "error" : "idle"}
        fileName={upload.uploading?.name}
        progress={upload.uploading ? upload.uploading.done / upload.uploading.total : undefined}
        error={upload.error}
        label="Hochladen"
        className="mb-3"
      />
      <ul className="flex flex-col gap-0.5">
        <Row
          icon={ICONS.inbox}
          label="Eingang"
          current={view === "inbox"}
          onClick={() => onView("inbox")}
          end={<Badge count={counts.inbox} />}
        />
        <Row
          icon={ICONS.reminder}
          label="Fristen"
          current={view === "due"}
          onClick={() => onView("due")}
          end={
            counts.due > 0 && (
              <span className="min-w-5 rounded-full bg-warning-tint px-1.5 text-center text-badge leading-[18px] font-bold text-warning-ink">
                {counts.due}
              </span>
            )
          }
        />
        <Row icon={ICONS.files} label="Alle Dokumente" current={view === "all"} onClick={() => onView("all")} end={<Count n={counts.all} />} />
        <Row icon={Star} label="Wichtige Papiere" current={view === "important"} onClick={() => onView("important")} end={<Count n={counts.important} />} />
        <Row icon={Car} label="Fahrzeuge" current={view === "vehicles"} onClick={() => onView("vehicles")} />
        {counts.photos > 0 && (
          <Row icon={ICONS.image} label="Fotos" current={view === "photos"} onClick={() => onView("photos")} end={<Count n={counts.photos} />} />
        )}
        <Row icon={ICONS.delete} label="Papierkorb" current={view === "trash"} onClick={() => onView("trash")} />
      </ul>
      {kinds.length > 0 && (
        <>
          <h2 className="mx-2 mt-4 mb-1 text-caption font-bold tracking-wide text-muted uppercase">Arten</h2>
          <ul className="flex flex-col gap-0.5">
            {kinds.map((k) => (
              <Row
                key={k}
                lead={<span aria-hidden="true" className={`size-2 shrink-0 rounded-full ${KIND_DOT[k]}`} />}
                label={KINDS[k]}
                current={view === `kind:${k}`}
                onClick={() => onView(`kind:${k}`)}
                end={<Count n={counts.kinds.get(k) ?? 0} />}
              />
            ))}
          </ul>
        </>
      )}
      <h2 className="mx-2 mt-4 mb-1 text-caption font-bold tracking-wide text-muted uppercase">Bereiche</h2>
      <ul className="flex flex-wrap gap-1.5 px-2" aria-describedby="areas-drop-hint">
        {w.areas.map((a) => (
          <AreaChip key={a.id} area={a} current={view === `area:${a.id}`} onClick={() => onView(`area:${a.id}`)} onDrop={(ids) => onAssign(a.id, ids)} />
        ))}
        <li>
          <button
            type="button"
            onClick={w.editAreas}
            className="rounded-full border border-dashed border-control px-3 py-1 text-meta text-muted hover:text-ink max-md:min-h-11 max-md:px-3.5 max-md:py-2.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
          >
            {w.areas.length ? "Bearbeiten" : "+ Bereich"}
          </button>
        </li>
      </ul>
      <p id="areas-drop-hint" className="sr-only">
        Dokumente aus der Liste lassen sich auf einen Bereich ziehen, oder über die Auswahl-Leiste zuweisen.
      </p>
      <div className="min-h-5 flex-1" />
      <section aria-label="Verbindungen" className="flex flex-col gap-1 rounded-card border border-hairline bg-surface p-3 text-meta">
        <h2 className="px-1 pb-1 font-bold">Verbindungen</h2>
        <Link dot={w.immich?.connected ? "bg-success" : "bg-faint"} onClick={() => onLink("immich")}>
          Immich · {w.immich?.connected ? "verbunden" : "nicht verbunden"}
        </Link>
        <Link dot={w.intake ? "bg-success" : "bg-faint"} onClick={() => onLink("pair")}>
          {w.intake ? `UwUMail/Scanner · ${w.intake === 1 ? "1 verbunden" : `${w.intake} verbunden`}` : "UwUMail oder Scanner verbinden"}
        </Link>
        <Link onClick={() => onLink("revoke")}>Verbindungen trennen</Link>
        {w.updates && (
          <Link dot={hasUpdate(w.updates) ? "bg-warning" : undefined} onClick={() => onLink("update")}>
            Version {w.updates.version}
            {hasUpdate(w.updates) && " · Update verfügbar"}
          </Link>
        )}
        <Link onClick={onLogout}>Abmelden</Link>
      </section>
    </nav>
  );
}

function Link({ dot, onClick, children }: { dot?: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex items-center gap-2 rounded-lg px-1 py-1 text-left max-md:min-h-11 max-md:py-2.5 hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
    >
      <span aria-hidden="true" className={`size-2 shrink-0 rounded-full ${dot ?? "bg-transparent"}`} />
      {children}
    </button>
  );
}

function AreaChip({
  area,
  current,
  onClick,
  onDrop,
}: {
  area: api.Area;
  current: boolean;
  onClick: () => void;
  onDrop: (ids: string[]) => void;
}) {
  const drop = useDropTarget<string[], HTMLButtonElement>({ accepts: (ids) => Array.isArray(ids) && ids.length > 0, onDrop });
  return (
    <li>
      <button
        type="button"
        {...drop.props}
        aria-current={current ? "page" : undefined}
        onClick={onClick}
        className="rounded-full border border-hairline bg-surface px-3 py-1 text-meta hover:border-pink max-md:min-h-11 max-md:px-3.5 max-md:py-2.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid aria-[current=page]:border-transparent aria-[current=page]:bg-pink-tint aria-[current=page]:font-semibold aria-[current=page]:text-pink-ink"
      >
        {area.name}
      </button>
    </li>
  );
}
