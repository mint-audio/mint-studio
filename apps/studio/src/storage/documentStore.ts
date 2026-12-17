import { invoke } from "@tauri-apps/api/core";

/** Plain JSON files in the app data directory: `<kind>/<name>.json` (profiles are shared as plain files). */
export type DocumentKind = "profiles" | "themes" | "settings";

export interface DocumentStore {
  readonly label: string;
  list(kind: DocumentKind): Promise<string[]>;
  read(kind: DocumentKind, name: string): Promise<string | null>;
  write(kind: DocumentKind, name: string, content: string): Promise<void>;
  remove(kind: DocumentKind, name: string): Promise<void>;
}

export const NAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9 ._-]{0,63}$/;
export const isValidName = (name: string): boolean => NAME_PATTERN.test(name) && !name.endsWith(" ") && !name.endsWith(".");

/** Backed by the Rust commands in src-tauri/src/documents.rs, which validate the same names. */
export const tauriDocumentStore: DocumentStore = {
  label: "App data folder",
  list: (kind) => invoke<string[]>("document_list", { kind }),
  read: (kind, name) => invoke<string | null>("document_read", { kind, name }),
  write: (kind, name, content) => invoke<void>("document_write", { kind, name, content }),
  remove: (kind, name) => invoke<void>("document_remove", { kind, name }),
};

/** For `npm run dev` in a browser and for tests, where there is no app data folder. */
export function browserDocumentStore(storage: Pick<Storage, "getItem" | "setItem" | "removeItem" | "key" | "length">): DocumentStore {
  const key = (kind: DocumentKind, name: string) => `mint-studio/${kind}/${name}`;
  const assertName = (name: string) => {
    if (!isValidName(name)) throw new Error(`"${name}" is not a valid name.`);
  };
  return {
    label: "Browser storage",
    async list(kind) {
      const prefix = key(kind, "");
      const names: string[] = [];
      for (let at = 0; at < storage.length; at += 1) {
        const stored = storage.key(at);
        if (stored?.startsWith(prefix)) names.push(stored.slice(prefix.length));
      }
      return names.sort();
    },
    async read(kind, name) {
      assertName(name);
      return storage.getItem(key(kind, name));
    },
    async write(kind, name, content) {
      assertName(name);
      storage.setItem(key(kind, name), content);
    },
    async remove(kind, name) {
      assertName(name);
      storage.removeItem(key(kind, name));
    },
  };
}

export const isTauri = (): boolean => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
