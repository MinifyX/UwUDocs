import { useEffect, useState } from "react";
import * as api from "../api";

/** Pictures of these pages of a PDF, loaded one after the other (each is a decrypt and a render on the server);
 * `large` at reading size for phones. */
export function usePagePictures(id: string, pages: readonly number[], large = false) {
  const [pics, setPics] = useState<Record<number, string>>({});
  const key = pages.join(",");
  useEffect(() => {
    let live = true;
    const urls: string[] = [];
    void (async () => {
      for (const n of key.split(",").map(Number)) {
        if (!live || !n) break;
        const url = await api.pagePicture(id, n, large).catch(() => null);
        if (!url) continue;
        // Gone meanwhile: nobody will revoke it later.
        if (!live) {
          URL.revokeObjectURL(url);
          break;
        }
        urls.push(url);
        setPics((p) => ({ ...p, [n]: url }));
      }
    })();
    return () => {
      live = false;
      urls.forEach((u) => URL.revokeObjectURL(u));
    };
  }, [id, key, large]);
  return pics;
}

export const range = (n: number) => Array.from({ length: n }, (_, i) => i + 1);
