import { Icon } from "./components/Icon";
import { useServices, useStudio } from "./services";
import { Workspace } from "./workspace/Workspace";

export function App() {
  const { studio } = useServices();
  const announcement = useStudio((state) => state.announcement);
  const notice = useStudio((state) => state.notice);
  return (
    <div className="app">
      <Workspace />
      {notice ? (
        <div className="toast" role="alert">
          <Icon name="warning" size={18} />
          <span className="toast-text"><strong>{notice.component}</strong> {notice.message}</span>
          <button type="button" className="studio-button studio-button-ghost" onClick={() => studio.dismissNotice()}>Dismiss</button>
        </div>
      ) : null}
      <div className="visually-hidden" role="status" aria-live="polite">{announcement}</div>
    </div>
  );
}
