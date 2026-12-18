import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useState, type ComponentType } from "react";

/**
 * A sheet whose code loads the first time it opens (Setup, Export, Settings, Plugins, Theme stay out of the startup bundle). Until then
 * it shows a skeleton; a load that fails says so with a retry. Once loaded, every later open renders at once.
 */
export function lazySheet(title: string, load: () => Promise<ComponentType>): ComponentType {
  let loaded: ComponentType | null = null;
  let pending: Promise<ComponentType> | null = null;
  const get = () => {
    pending ??= load().then((component) => (loaded = component), (error: unknown) => {
      pending = null;
      throw error;
    });
    return pending;
  };

  return function LazySheet() {
    const [content, setContent] = useState<{ readonly Content: ComponentType } | null>(() => (loaded ? { Content: loaded } : null));
    const [failure, setFailure] = useState<string | null>(null);
    const [attempt, setAttempt] = useState(0);
    useEffect(() => {
      if (content) return undefined;
      let live = true;
      get().then(
        (Content) => { if (live) setContent({ Content }); },
        (error: unknown) => { if (live) setFailure(error instanceof Error ? error.message : String(error)); },
      );
      return () => { live = false; };
    }, [content, attempt]);

    if (content) return <content.Content />;
    if (failure) {
      return (
        <div className="side-sheet-pending">
          <StateBlock kind="failed" title={`${title} could not open`} detail={`${failure} Try again; if it keeps failing, restart Mint Studio.`}>
            <button type="button" className="studio-button" onClick={() => { setFailure(null); setAttempt((count) => count + 1); }}>Try again</button>
          </StateBlock>
        </div>
      );
    }
    return <div className="side-sheet-pending"><Skeleton lines={6} label={`Opening ${title}`} /></div>;
  };
}
