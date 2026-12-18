import { Dialog, Spinner } from "@uwusuite/design";
import { useState } from "react";
import type * as api from "../api";
import { useWorkspace } from "../context";
import { label } from "../model";
import { DocViewer } from "../viewer";

export interface Decrypted {
  url: string;
  bytes: Uint8Array;
}

const BOX = "h-[60dvh] min-h-80 w-full lg:h-[72dvh]";

/** The document in the viewer; "Groß ansehen" opens it over the whole window. */
export function Preview({ doc, file }: { doc: api.Doc; file: Decrypted | null }) {
  const w = useWorkspace();
  const [big, setBig] = useState(false);
  // Opened from a search: start on the hit's page, with the words looked for.
  const [query] = useState(() => (doc.page != null ? w.query() : ""));
  if (!file)
    return (
      <div className={`${BOX} grid place-items-center rounded-card border border-hairline bg-elevated`}>
        <Spinner />
      </div>
    );
  const shared = { doc, file: file.bytes, page: doc.page ?? 1, query };
  return (
    <>
      <DocViewer {...shared} onExpand={() => setBig(true)} className={BOX} />
      {big && (
        <Dialog
          open
          onClose={() => setBig(false)}
          title={label(doc)}
          width="viewer"
          className="max-sm:m-0 max-sm:h-dvh max-sm:max-h-none max-sm:w-screen max-sm:max-w-none max-sm:rounded-none max-sm:pb-[env(safe-area-inset-bottom,0px)]"
        >
          <div className="flex h-full min-h-0 flex-col px-3 pt-1 pb-3 sm:px-6">
            <DocViewer {...shared} className="min-h-0 flex-1" />
          </div>
        </Dialog>
      )}
    </>
  );
}
