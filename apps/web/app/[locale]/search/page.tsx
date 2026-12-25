import { Suspense } from "react";
import { SearchView } from "@/components/SearchView";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("search.title");

export default function SearchPage() {
  return (
    <Suspense fallback={<Loading />}>
      <SearchView />
    </Suspense>
  );
}