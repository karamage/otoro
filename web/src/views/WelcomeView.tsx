import { Plus } from "lucide-react";
import { useT } from "../i18n";
import { Logo } from "../App";

export function WelcomeView({ onAdd, compact }: { onAdd: () => void; compact?: boolean }) {
  const t = useT();
  return (
    <div className="welcome">
      <div style={{ width: 56, height: 56 }}>
        <Logo />
      </div>
      <h1>{t("welcome.title")}</h1>
      <p>{t("welcome.body")}</p>
      {!compact && (
        <>
          <ol>
            <li>{t("welcome.step1")}</li>
            <li>{t("welcome.step2")}</li>
            <li>{t("welcome.step3")}</li>
          </ol>
          <div className="actions">
            <button className="btn primary" onClick={onAdd}>
              <Plus size={14} /> {t("app.addRepo")}
            </button>
          </div>
          <p className="mute small" style={{ marginTop: 24 }}>
            {t("welcome.demo")} <code className="code">npx otoro demo</code>
          </p>
        </>
      )}
    </div>
  );
}
