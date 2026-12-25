import { Suspense } from "react";
import { PreserveView } from "@/components/MiscViews";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("preserve.title");

export default function PreservePage() {
  return (
    <Suspense fallback={<Loading />}>
      <PreserveView />
    </Suspense>
  );
}