import { Suspense } from "react";
import { EditionView } from "@/components/RecordViews";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("edition.details");

export default function EditionPage() {
  return (
    <Suspense fallback={<Loading />}>
      <EditionView />
    </Suspense>
  );
}