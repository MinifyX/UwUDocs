import { createContext, useContext } from "react";
import type * as api from "./api";

/** What every part of the open workspace needs: the areas, Immich, and the ways back to the workspace. */
export interface Workspace {
  areas: api.Area[];
  immich: api.Immich | null;
  /** The version and newer ones; `null` for everybody but the admin. */
  updates: api.Updates | null;
  /** UwUMail and scanners that can hand in files; null while loading. */
  intake: number | null;
  /** A document from the full list, by id. */
  find: (id: string) => api.Doc | undefined;
  /** Opens a document; `edit` opens its facts for editing. */
  open: (doc: api.Doc, edit?: boolean) => void;
  /** Opens the split dialog with these cuts. */
  split: (doc: api.Doc, cuts: number[]) => void;
  /** Opens the dialog to crop its pages. */
  crop: (doc: api.Doc) => void;
  /** Opens the dialog to take pages out. */
  removePages: (doc: api.Doc) => void;
  /** Ticks inbox entries off. */
  ack: (keys: string[]) => void;
  /** Something changed on the server: load again. `gone`: this document is no longer there. */
  changed: (gone?: string) => void;
  fail: (e: unknown) => void;
  /** What is in the search box now (read when needed, so typing does not render everything again). */
  query: () => string;
  connectImmich: () => void;
  editAreas: () => void;
}

export const WorkspaceContext = createContext<Workspace | null>(null);

export function useWorkspace() {
  const w = useContext(WorkspaceContext);
  if (!w) throw new Error("outside the workspace");
  return w;
}
