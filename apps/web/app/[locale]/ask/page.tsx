import { Suspense } from "react";
import { AskView } from "@/components/AskView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("ask.title");

export default function AskPage() {
  return (
    <Suspense fallback={<Loading />}>
      <AskView />
    </Suspense>
  );
}