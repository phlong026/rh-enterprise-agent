import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Identity } from "../lib/trial";
import "./OfflineKit.css";

type Props = {
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onIdentity: (value: Identity) => void;
};
type Registration = { tenant_id: string; subject: string; device_id: string; challenge: string };
type Prompt = { kind: "register" } | { kind: "open"; file: File };
const maxBytes = 96 * 1024;
const inUse = "该设备登记正在使用，请先退出其他试用窗口";
const hex64 = (value: string) => value.length === 64 && [...value].every(c => "0123456789abcdef".includes(c));
const validId = (s: string) => s.length > 0 && s.length <= 100 && [...s].every(c =>
  (c >= "0" && c <= "9") || (c >= "A" && c <= "Z") || (c >= "a" && c <= "z") || c === "_" || c === "-");

// 只在确认后读取一次文件。前端检查文件格式，登记、授权、时限与包签名均由宿主核对。
function readKit(file: File, reader: FileReader) {
  return new Promise<string>((resolve, reject) => {
    const failed = () => reject(new Error("无法读取介质，请选择完整的 UTF-8 JSON 文件。"));
    reader.onabort = reader.onerror = failed;
    reader.onload = () => {
      try {
        const bytes = reader.result;
        if (!bytes || typeof bytes === "string" || bytes.byteLength !== file.size || bytes.byteLength > maxBytes) return failed();
        const raw = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
        const value = JSON.parse(raw);
        if (!value || typeof value !== "object" || Array.isArray(value)) return failed();
        resolve(raw);
      } catch { failed(); }
    };
    reader.readAsArrayBuffer(file);
  });
}

export default function OfflineKit({ busy, setBusy, onIdentity }: Props) {
  const [registering, setRegistering] = useState(true);
  const [publicKey, setKey] = useState("");
  const [tenantId, setTenant] = useState("");
  const [subject, setSubject] = useState("");
  const [deviceId, setDevice] = useState("");
  const [registration, setRegistration] = useState("");
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const output = useRef<HTMLTextAreaElement>(null);
  const reading = useRef<FileReader | null>(null);
  const generation = useRef(0);
  const pending = useRef(false);
  const key = publicKey.trim().toLowerCase();

  useEffect(() => () => {
    generation.current++;
    reading.current?.abort();
  }, []);

  function reset(keepRegistration = false) {
    generation.current++;
    setPrompt(null);
    setStatus("");
    setError("");
    if (!keepRegistration) setRegistration("");
  }

  function ask(next: Prompt) {
    if (busy || pending.current) return;
    reset(true);
    if (!hex64(key)) return setError("请核对管理员单独提供的 64 位十六进制企业公钥。");
    if (next.kind === "register") {
      if (![tenantId, subject, deviceId].every(value => validId(value.trim()))) {
        return setError("企业标识、成员账号和设备编号各需 1 至 100 位英文字母、数字、短横线或下划线。");
      }
    } else if (!next.file.name.toLowerCase().endsWith(".json") || !next.file.size || next.file.size > maxBytes) {
      return setError("请选择非空且不超过 96 KiB 的 JSON 介质文件。");
    }
    setPrompt(next);
  }

  async function submit() {
    if (!prompt || busy || pending.current) return;
    pending.current = true;
    setBusy(true);
    setPrompt(null);
    const token = ++generation.current;
    const current = () => token === generation.current;
    let failure = "登记未完成，请核对企业、成员、设备编号及公钥后重试。";
    try {
      if (prompt.kind === "register") {
        setRegistration("");
        const ids = { tenantId: tenantId.trim(), subject: subject.trim(), deviceId: deviceId.trim() };
        const entry = await invoke<Registration>("register_isolated_device", { ...ids, publicKey: key });
        if (!current()) return;
        const { tenant_id, subject: member, device_id, challenge } = entry;
        if (tenant_id !== ids.tenantId || member !== ids.subject || device_id !== ids.deviceId || !hex64(challenge)) {
          throw Error();
        }
        setRegistration(JSON.stringify({ tenant_id, subject: member, device_id, challenge }));
        setStatus("登记完成。请把下方四项信息交给管理员签发介质。");
      } else {
        failure = "无法读取介质，请选择完整的 UTF-8 JSON 文件。";
        const reader = new FileReader();
        reading.current = reader;
        const content = await readKit(prompt.file, reader);
        reading.current = null;
        if (!current()) return;
        failure = "介质核验未通过。请核对本机登记、独立公钥、授权期限与企业技能，必要时请管理员重新签发。";
        const identity = await invoke<Identity>("open_isolated_workspace", { publicKey: key, content });
        if (!current()) return;
        if (identity.offline !== true || !identity.isolated || !Object.keys(identity.isolated).length ||
            !identity.scope || identity.scope === "local" || !(identity.expires_at > Date.now())) throw Error();
        onIdentity(identity);
      }
    } catch (reason) {
      // 解析异常或宿主错误可能包含介质片段，绝不回显原文。
      if (current()) setError(reason === inUse ? inUse : failure);
    } finally {
      reading.current = null;
      pending.current = false;
      if (current()) setBusy(false);
    }
  }

  async function copy() {
    const token = generation.current;
    try {
      await navigator.clipboard.writeText(registration);
      if (token === generation.current) setStatus("登记信息已复制，请通过受信渠道交给管理员。");
    } catch {
      if (token !== generation.current) return;
      output.current?.select();
      setStatus("无法自动复制，已选中登记信息，请手动复制。");
    }
  }

  return <section className="paper settings-block offline-kit" aria-label="隔离设备" aria-busy={busy}>
    <h2>隔离设备</h2>
    <p>先核对管理员单独提供的企业公钥，在本机登记后，再导入签发的介质。</p>
    <div className="row" role="group" aria-label="隔离设备操作">
      {["登记设备", "导入介质"].map((label, index) =>
        <button key={label} type="button" disabled={busy} aria-pressed={registering === (index === 0)}
          className={registering === (index === 0) ? "dark-btn" : "soft-btn"}
          onClick={() => { if (registering !== (index === 0)) { reset(true); setRegistering(index === 0); } }}>{label}</button>)}
    </div>
    <label className="stack">企业公钥
      <input autoComplete="off" spellCheck={false} value={publicKey} disabled={busy} placeholder="粘贴独立核对的 64 位公钥"
        onChange={e => { reset(); setKey(e.currentTarget.value); }} />
    </label>
    {registering ? <>
      <div className="kit-ids">
        <label className="stack">企业标识<input disabled={busy} autoComplete="off" value={tenantId}
          onChange={e => { reset(); setTenant(e.currentTarget.value); }} /></label>
        <label className="stack">成员账号<input disabled={busy} autoComplete="off" value={subject}
          onChange={e => { reset(); setSubject(e.currentTarget.value); }} /></label>
        <label className="stack">设备编号<input disabled={busy} autoComplete="off" value={deviceId}
          onChange={e => { reset(); setDevice(e.currentTarget.value); }} /></label>
      </div>
      <button type="button" className="soft-btn" disabled={busy || !!prompt}
        onClick={() => ask({ kind: "register" })}>{registration ? "重新登记设备" : "生成登记信息"}</button>
    </> : <>
      <p>请使用在本机登记时核对的企业公钥。仅选择管理员交付的 UTF-8 JSON 文件，最大 96 KiB。</p>
      <label className="stack">选择隔离介质
        <input type="file" accept=".json,application/json" disabled={busy}
          onChange={e => {
            const file = e.currentTarget.files?.[0];
            e.currentTarget.value = "";
            if (file) ask({ kind: "open", file });
          }} />
      </label>
    </>}
    {prompt && <div role="alertdialog" className="kit-check" aria-label={prompt.kind === "register" ? "核对设备登记" : "核对隔离介质"}>
      {prompt.kind === "register" ? <>
        <strong>{tenantId.trim()} · {subject.trim()} · {deviceId.trim()}</strong>
        <p>重新登记会使本机此前登记对应的旧介质失效。已有可用介质时，请取消并选择「导入介质」。</p>
      </> : <>
        <strong><bdi>{prompt.file.name}</bdi> · {prompt.file.size.toLocaleString("zh-CN")} 字节</strong>
        <p>介质包含签名授权和企业技能。核验通过后将切换工作区，清除未提交的输入。只可启用获准版本，授权自签发起最长 30 分钟。</p>
      </>}
      <p>请核对完整公钥 <code>{key}</code></p>
      <div className="row">
        <button className="dark-btn" disabled={busy} onClick={submit}>{prompt.kind === "register" ? "确认登记设备" : "确认导入并进入"}</button>
        <button className="soft-btn" disabled={busy} onClick={() => reset(true)}>取消</button>
      </div>
    </div>}
    {status && <p role="status" className="success">{status}</p>}
    {error && <p role="alert" className="form-error">{error}</p>}
    {registering && registration && !prompt && <>
      <label className="stack">设备登记信息<textarea ref={output} readOnly spellCheck={false} rows={4} value={registration} /></label>
      <button type="button" className="soft-btn" disabled={busy} onClick={copy}>复制登记信息</button>
    </>}
  </section>;
}
