import { Spinner } from "@uwusuite/design";
import { lazy, Suspense, type ComponentProps } from "react";
import type { ViewerProps } from "./Viewer";

// pdf.js is big: the viewer comes in its own chunk, loaded on first use.
const Viewer = lazy(() => import("./Viewer"));
const FitPageLazy = lazy(() => import("./Viewer").then((m) => ({ default: m.FitPage })));

const Wait = ({ className = "" }: { className?: string }) => (
  <div className={`grid place-items-center ${className}`}>
    <Spinner />
  </div>
);

/** The document viewer (see Viewer.tsx), loaded lazily. */
export function DocViewer(props: ViewerProps) {
  return (
    <Suspense fallback={<Wait className={props.className} />}>
      <Viewer {...props} />
    </Suspense>
  );
}

/** One page fitted into its (positioned) box, loaded lazily. */
export function FitPage(props: ComponentProps<typeof FitPageLazy>) {
  return (
    <Suspense fallback={<Wait className="absolute inset-0" />}>
      <FitPageLazy {...props} />
    </Suspense>
  );
}
