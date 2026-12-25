import { Suspense } from "react";
import { ConnectionsView } from "@/components/ConnectionsView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("graph.title");

export default function ConnectionsPage() {
  return (
    <Suspense fallback={<Loading />}>
      <ConnectionsView />
    </Suspense>
  );
}
