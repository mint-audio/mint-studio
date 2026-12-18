import type { SystemBridge } from "../system";

/** Fictional answers for the browser preview: every picker chooses a path under `/mock`, and reveal does nothing visible. */
export class MockSystem implements SystemBridge {
  readonly revealed: string[] = [];

  async pickFile(options: Parameters<SystemBridge["pickFile"]>[0]): Promise<string | null> {
    return `/mock/files/chosen.${options.filters?.[0]?.extensions[0] ?? "dat"}`;
  }

  async pickFolder(): Promise<string | null> {
    return "/mock/folder";
  }

  async pickSaveFile(options: Parameters<SystemBridge["pickSaveFile"]>[0]): Promise<string | null> {
    return `/mock/save/${options.defaultName}`;
  }

  async reveal(path: string): Promise<void> {
    this.revealed.push(path);
  }
}
