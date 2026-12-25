import { Suspense } from "react";
import { CurateView } from "@/components/curate/CurateView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("curate.title");

export default function CuratePage() {
  return (
    <Suspense fallback={<Loading />}>
      <CurateView />
    </Suspense>
  );
}