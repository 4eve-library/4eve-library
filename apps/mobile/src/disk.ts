// The app's storage on the device (expo-file-system), behind the Disk interface the shelf uses.
import { Directory, File, Paths } from "expo-file-system";
import type { Disk } from "./shelf.ts";

const root = new Directory(Paths.document, "4eve");

function file(name: string): File {
  if (!root.exists) root.create({ intermediates: true, idempotent: true });
  return new File(root, name);
}

export const disk: Disk = {
  async readText(name) {
    const f = file(name);
    return f.exists ? f.text() : null;
  },
  async writeText(name, text) {
    const f = file(name);
    if (!f.exists) f.create();
    f.write(text);
  },
  async readBytes(name) {
    const f = file(name);
    return f.exists ? f.bytes() : null;
  },
  async writeBytes(name, data) {
    const f = file(name);
    if (!f.exists) f.create();
    f.write(data);
  },
  async remove(name) {
    const f = file(name);
    if (f.exists) f.delete();
  },
  async free() {
    const space = Paths.availableDiskSpace;
    return typeof space === "number" && space > 0 ? space : null;
  },
};
