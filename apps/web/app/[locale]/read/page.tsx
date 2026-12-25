import { Suspense } from "react";
import { ReaderView } from "@/components/reader/ReaderView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("action.read");

export default function ReadPage() {
  return (
    <Suspense fallback={<Loading />}>
      <ReaderView />
    </Suspense>
  );
}