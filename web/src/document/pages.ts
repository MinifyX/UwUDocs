import { useEffect, useState } from "react";
import * as api from "../api";
import { showsImage } from "./kind";

/** A photo as a picture the browser shows; throws when the file is something else or damaged. */
async function photo(id: string, type: string) {
  const blob = new Blob([(await api.download(id)) as Uint8Array<ArrayBuffer>], { type });
  (await createImageBitmap(blob)).close();
  return URL.createObjectURL(blob);
}

/** Pictures of these pages of a document, loaded one after the other (each is a decrypt and a render on the server);
 * `large` at reading size. A photo the browser shows (`type`) is its own one page. A page that has none is `""`. */
export function usePagePictures(id: string, pages: readonly number[], large = false, type = "application/pdf") {
  const [pics, setPics] = useState<Record<number, string>>({});
  const key = pages.join(",");
  useEffect(() => {
    let live = true;
    const urls: string[] = [];
    void (async () => {
      for (const n of key.split(",").map(Number)) {
        if (!live || !n) break;
        const own = n === 1 && showsImage(type) ? await photo(id, type).catch(() => null) : null;
        const url = own ?? (await api.pagePicture(id, n, large).catch(() => null));
        if (!url) {
          if (live) setPics((p) => ({ ...p, [n]: "" }));
          continue;
        }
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
  }, [id, key, large, type]);
  return pics;
}

export const range = (n: number) => Array.from({ length: n }, (_, i) => i + 1);

const texts = new Map<string, Promise<string>>();

/** The text read from a document, for files without page pictures (mails, office files); `on` false: not needed. */
export function useDocText(id: string, on: boolean) {
  const [text, setText] = useState<string | null>(null);
  useEffect(() => {
    if (!on) return;
    let live = true;
    let t = texts.get(id);
    if (!t) {
      t = api.details(id).then(
        (d) => d.text,
        () => {
          texts.delete(id);
          return "";
        },
      );
      texts.set(id, t);
    }
    void t.then((v) => live && setText(v));
    return () => {
      live = false;
    };
  }, [id, on]);
  return text;
}
