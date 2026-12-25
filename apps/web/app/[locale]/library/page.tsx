import { Suspense } from "react";
import { LibraryView } from "@/components/LibraryView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("library.title");

export default function LibraryPage() {
  return (
    <Suspense fallback={<Loading />}>
      <LibraryView />
    </Suspense>
  );
}