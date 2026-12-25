import { Suspense } from "react";
import { SettingsView } from "@/components/MiscViews";
import { Loading } from "@/components/ui";
import { pageMetadata } from "@/lib/metadata";

export const generateMetadata = pageMetadata("settings.title");

export default function SettingsPage() {
  return (
    <Suspense fallback={<Loading />}>
      <SettingsView />
    </Suspense>
  );
}