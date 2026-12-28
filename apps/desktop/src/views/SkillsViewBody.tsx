import { useCallback, useEffect, useState } from "react";
import { readTrialSkillBody, type TrialSkill, type TrialSkillBody } from "../lib/skillRuntime";

type Props = { scope: string; row: TrialSkill };

export default function SkillBodyReader({ scope, row }: Props) {
  const [attempt, setAttempt] = useState(0);
  const close = useCallback(() => setAttempt(0), []);
  if (!["installed", "active", "standby"].includes(row.state)) return null;
  const label = (attempt ? "收起" : "查看") + (row.source === "builtin" ? "内置声明" : "正文");
  return <div className="skill-details">
    <button type="button" aria-label={label + " v" + row.version} aria-expanded={!!attempt}
      onClick={() => setAttempt(attempt ? 0 : 1)}>{label}</button>
    {!!attempt && <BodyText key={attempt} scope={scope} row={row} close={close} retry={() => setAttempt(n => n + 1)} />}
  </div>;
}

// 每次展开都向宿主重取。收起、导航、切换身份及重新核验时销毁本次请求和结果。
function BodyText({ scope, row, close, retry }: Props & { close: () => void; retry: () => void }) {
  const [body, setBody] = useState<TrialSkillBody>();
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    let expiry: number | undefined;
    const dismiss = () => { live = false; close(); };
    const hide = () => { if (document.hidden) dismiss(); };
    window.addEventListener("blur", dismiss);
    window.addEventListener("pagehide", dismiss);
    document.addEventListener("visibilitychange", hide);
    readTrialSkillBody(scope, row).then(result => {
      if (!live) return;
      if (document.hidden) { dismiss(); return; }
      if (result.format !== (row.source === "builtin" ? "builtin" : "markdown")
        || typeof result.text !== "string" || result.text.length > 64 * 1024) {
        throw Error("技能内容无法核对，请刷新列表。");
      }
      if (scope !== "local" || result.valid_until !== null) {
        const until = result.valid_until;
        if (until === null || !Number.isSafeInteger(until) || until <= Date.now()) {
          throw Error("授权已到期，请重新核对身份。");
        }
        expiry = window.setTimeout(dismiss, Math.min(until - Date.now(), 2_147_483_647));
      }
      setBody(result);
    }).catch(reason => { if (live) setError(String(reason)); });
    return () => {
      live = false;
      window.clearTimeout(expiry);
      window.removeEventListener("blur", dismiss);
      window.removeEventListener("pagehide", dismiss);
      document.removeEventListener("visibilitychange", hide);
    };
  }, [scope, row, close]);

  if (error) return <p role="alert" className="skill-warning">{error} <button type="button" onClick={retry}>重新读取</button></p>;
  if (!body) return <p role="status">正在核验原件…</p>;
  return <div className="skill-meta">
    <p>{body.format === "builtin" ? "应用内置声明，无独立 SKILL.md。" : "SKILL.md 只读原文，查看时不执行任何步骤。"}</p>
    <pre tabIndex={0} aria-label={row.name + " v" + row.version} className="skill-note"
      style={{ maxHeight: "21rem", overflow: "auto", overflowWrap: "anywhere", font: "inherit" }}>{body.text}</pre>
  </div>;
}
