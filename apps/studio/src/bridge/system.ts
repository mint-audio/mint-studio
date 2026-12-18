/** A file type filter for the system pickers. */
export interface FileFilter {
  readonly name: string;
  /** Extensions without the dot. */
  readonly extensions: readonly string[];
}

/**
 * System dialogs and the file manager, for the flows that need a path the user chooses (rekordbox XML, a sources file, model weights,
 * an export target) or want to show one ("Open folder"). Every picker resolves `null` when the user cancels.
 */
export interface SystemBridge {
  pickFile(options: { readonly title: string; readonly filters?: readonly FileFilter[] }): Promise<string | null>;
  pickFolder(options: { readonly title: string }): Promise<string | null>;
  pickSaveFile(options: { readonly title: string; readonly defaultName: string; readonly filters?: readonly FileFilter[] }): Promise<string | null>;
  /** Shows a file or folder in the system file manager. */
  reveal(path: string): Promise<void>;
}
