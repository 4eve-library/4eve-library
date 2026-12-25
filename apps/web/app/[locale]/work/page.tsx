import { Suspense } from "react";
import { WorkView } from "@/components/RecordViews";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("edition.work");

export default function WorkPage() {
  return (
    <Suspense fallback={<Loading />}>
      <WorkView />
    </Suspense>
  );
}