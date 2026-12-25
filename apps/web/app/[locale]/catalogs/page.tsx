import { Suspense } from "react";
import { CatalogsView } from "@/components/CatalogsView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("catalogs.title");

export default function CatalogsPage() {
  return (
    <Suspense fallback={<Loading />}>
      <CatalogsView />
    </Suspense>
  );
}