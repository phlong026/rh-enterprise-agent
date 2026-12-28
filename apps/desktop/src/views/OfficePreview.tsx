import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import "./OfficePreview.css";

export interface OfficePreviewProps {
  kind: string;
  preview: unknown;
  revision: number;
  page: number;
  onPageChange: (page: number) => void;
  onReadyChange?: (ready: boolean) => void;
  photos?: string[];
}

const rowLimit = 12;
const actionLimit = 6;
const statusLabels = {
  matched: "一致", amount_diff: "金额差异", flow_only: "仅流水", ledger_only: "仅台账", needs_review: "待复核",
};
type Group = {
  store: string; date: string; doc_no: string; status: keyof typeof statusLabels;
  flow_rows: number[]; ledger_rows: number[];
  flow_cents: number | null; ledger_cents: number | null; diff_cents: number | null;
  reason?: string | null;
};
type ReviewRow = { group_index: number; side: string; row: number; amount_cents: number };
type Source = { row_count: number; stores: string[]; date_min: string; date_max: string; currency: string; total_cents: number };
type Book = {
  format: "XLSX"; groups: Group[]; review: ReviewRow[]; net: number | null;
  sources: Source[]; detailPages: number; total: number;
};
type Action = { index: number; text: string; owner: string; due: string; source_quote: string };
type Minutes = { format: "DOCX"; title: string; decisions: string[]; actions: Action[]; total: number };
const slideKinds = ["cover", "overall", "breakdown", "photos", "deviation", "next_week"] as const;
type Slide = { index: number; title: string; kind: typeof slideKinds[number]; fields: Record<string, string>; photos: string[] };
type Deck = { format: "PPTX"; slides: Slide[]; total: number };

const record = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown): v is string => typeof v === "string";
const strings = (v: unknown): v is string[] => Array.isArray(v) && v.every(text);
const ordinal = (v: unknown) => Number.isSafeInteger(v) && Number(v) > 0;
const rows = (v: unknown): v is number[] => Array.isArray(v) && v.every(ordinal);
const amount = (v: unknown) => v === null || Number.isSafeInteger(v);

function isGroup(v: unknown): v is Group {
  return record(v) && text(v.store) && text(v.date) && text(v.doc_no) && text(v.status)
    && Object.prototype.hasOwnProperty.call(statusLabels, v.status)
    && rows(v.flow_rows) && rows(v.ledger_rows) && [v.flow_cents, v.ledger_cents, v.diff_cents].every(amount)
    && (v.reason == null || text(v.reason));
}

function isSource(v: unknown): v is Source {
  return record(v) && ordinal(v.row_count) && strings(v.stores) && Number.isSafeInteger(v.total_cents)
    && text(v.date_min) && text(v.date_max) && text(v.currency);
}

function isSlide(v: unknown, i: number): v is Slide {
  return record(v) && v.index === i + 1 && v.kind === slideKinds[i] && text(v.title)
    && record(v.fields) && Object.values(v.fields).every(text) && strings(v.photos) && v.photos.length <= 2;
}

// 仅解释本地任务的三种结构化结果。外部文档、路径和 HTML 都不是预览输入。
function parse(kind: string, data: unknown): Book | Deck | Minutes | null {
  if (!record(data)) return null;
  if (kind === "weekly" && Array.isArray(data.pages) && data.pages.length === 6 && data.pages.every(isSlide)) {
    return { format: "PPTX", slides: data.pages, total: 6 };
  }
  if (kind === "minutes" && text(data.title) && Array.isArray(data.actions)) {
    const decisions = data.decisions ?? [];
    const actions = data.actions;
    if (!strings(decisions) || (actions.length + decisions.length === 0) || !actions.every((a, i): a is Action =>
      record(a) && a.index === i + 1 && [a.text, a.owner, a.due, a.source_quote].every(text))) return null;
    return { format: "DOCX", title: data.title, decisions, actions, total: Math.ceil((actions.length + decisions.length) / actionLimit) };
  }
  if (kind === "recon" && Array.isArray(data.groups) && data.groups.length && data.groups.every(isGroup)) {
    const groups = data.groups;
    const review = data.review_rows === undefined ? [] : data.review_rows;
    if (!Array.isArray(review) || !review.every((r): r is ReviewRow => record(r)
      && Number.isSafeInteger(r.group_index) && Number(r.group_index) >= 0 && Number(r.group_index) < groups.length
      && (r.side === "流水" || r.side === "台账") && ordinal(r.row) && Number.isSafeInteger(r.amount_cents))) return null;
    const pending = data.needs_review !== false || review.length || groups.some(g => g.status === "needs_review");
    const net = !pending && typeof data.net_difference_cents === "number" && Number.isSafeInteger(data.net_difference_cents)
      ? data.net_difference_cents : null;
    const detailPages = Math.ceil(groups.length / rowLimit);
    const sources = isSource(data.flow) && isSource(data.ledger) ? [data.flow, data.ledger] : [];
    return { format: "XLSX", groups, review, net, sources, detailPages, total: detailPages + 1 + Math.max(1, Math.ceil(review.length / rowLimit)) };
  }
  return null;
}

const yuan = new Intl.NumberFormat("zh-CN", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const money = (cents: number | null) => cents === null ? "—" : yuan.format(cents / 100);

function SourceAmount({ cents, source }: { cents: number | null; source: number[] }) {
  return <td className="op-num">
    {source.length === 1 ? money(cents) : "—"}
    {source.length > 0 && <small>{source.length > 5 ? source.length + " 笔，见待复核" : "第 " + source.join("、") + " 行"}</small>}
  </td>;
}

function Ledger({ book, page, change }: { book: Book; page: number; change: (n: number) => void }) {
  const { groups, review, net, detailPages } = book;
  const sheet = page <= detailPages ? 0 : page === detailPages + 1 ? 1 : 2;
  const first = (sheet === 0 ? page - 1 : page - detailPages - 2) * rowLimit;
  const sheetPages = [1, detailPages + 1, detailPages + 2];
  const labels = ["差异明细", "汇总", "待复核"];
  const totals = sheet !== 1 ? [] : Object.entries(statusLabels).map(([id, label]) => ({ label, count: groups.filter(g => g.status === id).length }));
  return <div className="op-book">
    <div className="op-ledger-heading">
      <div><h2>收款差异核对</h2><p>共 {groups.length} 组 · 流水减台账 · 单位为元</p></div>
      {net === null ? <strong className="op-alert">净差暂不确认</strong> : <strong className="op-net">净差 {money(net)} 元</strong>}
    </div>
    <nav className="op-sheets" aria-label="工作表">
      {labels.map((label, i) => <button type="button" key={label} aria-pressed={sheet === i}
        onClick={() => { if (sheet !== i) change(sheetPages[i]); }}>{label}{i === 2 && review.length > 0 && <span>{review.length}</span>}</button>)}
    </nav>
    {sheet === 1 && book.sources.length === 2 && <section className="op-sources" aria-label="两表口径">
      {book.sources.map((s, i) => <div key={i}>
        <b>{i === 0 ? "流水" : "台账"} · {s.row_count} 行 · {s.stores.length} 家门店</b>
        <span>{s.date_min}{s.date_max !== s.date_min && " 至 " + s.date_max}</span>
        <span>原表合计 {money(s.total_cents)} {s.currency}</span>
      </div>)}
    </section>}
    <div className="op-table-wrap" key={page} tabIndex={0} aria-label={labels[sheet] + "数据区"}>
      {sheet === 0 && <table aria-label="差异明细">
        <thead><tr><th>单据号</th><th>门店 / 日期</th><th className="op-num">流水</th><th className="op-num">台账</th><th className="op-num">差额</th><th>分类</th></tr></thead>
        <tbody>{groups.slice(first, first + rowLimit).map((g, i) => <tr key={i}>
          <th scope="row">{g.doc_no}</th><td>{g.store}<small>{g.date}</small></td>
          <SourceAmount source={g.flow_rows} cents={g.flow_cents} />
          <SourceAmount source={g.ledger_rows} cents={g.ledger_cents} />
          <td className="op-num">{g.status === "needs_review" ? "—" : money(g.diff_cents)}</td>
          <td className={g.status === "matched" ? "op-ok" : "op-alert"}>{statusLabels[g.status]}{g.reason && <small>{g.reason}</small>}</td>
        </tr>)}</tbody>
      </table>}
      {sheet === 1 && <table aria-label="对账汇总">
        <thead><tr><th>分类</th><th className="op-num">组数</th></tr></thead>
        <tbody>{totals.map(item => <tr key={item.label}><th scope="row">{item.label}</th><td className="op-num">{item.count}</td></tr>)}</tbody>
      </table>}
      {sheet === 2 && (review.length > 0 ? <table aria-label="待复核原始记录">
        <thead><tr><th>单据号</th><th>门店 / 日期</th><th>来源</th><th>原表行号</th><th className="op-num">原始金额</th></tr></thead>
        <tbody>{review.slice(first, first + rowLimit).map((r, i) => {
          const group = groups[r.group_index];
          return <tr key={i}><th scope="row">{group.doc_no}</th><td>{group.store}<small>{group.date}</small></td>
            <td>{r.side}</td><td>第 {r.row} 行</td><td className="op-num">{money(r.amount_cents)}</td></tr>;
        })}</tbody>
      </table> : <p className="op-empty">{net === null ? "请回到差异明细核对来源行号" : "没有待复核记录"}</p>)}
    </div>
    {(sheet === 0 || sheet === 2 && review.length > 0) && <p className={"op-footnote op-pan op-pan-" + sheet}>表格可左右滚动查看其余列。</p>}
    {sheet === 0 && <p className="op-footnote">金额下方为原表行号。横线表示缺单或金额尚未确认。</p>}
  </div>;
}

function MinutesPage({ doc, page }: { doc: Minutes; page: number }) {
  const start = (page - 1) * actionLimit;
  const decisions = doc.decisions.slice(start, start + actionLimit);
  const offset = Math.max(0, start - doc.decisions.length);
  const actions = doc.actions.slice(offset, offset + actionLimit - decisions.length);
  return <div className="op-minutes">
    <h2>{doc.title || "会议标题待补"}</h2>
    {(decisions.length > 0 || !doc.decisions.length && page === 1) && <>
      <h3>会议决议</h3>
      {decisions.length > 0 ? <ol start={start + 1}>{decisions.map((d, i) => <li key={i}>{d}</li>)}</ol> : <p className="op-alert">待补</p>}
    </>}
    {(actions.length > 0 || !doc.actions.length) && <h3>行动项</h3>}
    {!doc.actions.length && <p className="op-alert">待补</p>}
    {actions.map(a => <section className="op-action" key={a.index}>
      <h4><span>{a.index}.</span> {a.text}</h4>
      <dl>
        <div><dt>责任人</dt><dd className={a.owner === "待补" ? "op-alert" : ""}>{a.owner}</dd></div>
        <div><dt>截止日期</dt><dd className={a.due === "待补" ? "op-alert" : ""}>{a.due}</dd></div>
      </dl>
      <blockquote><span>来源摘录</span>{a.source_quote}</blockquote>
    </section>)}
  </div>;
}

function Meter({ label, value }: { label: string; value: string }) {
  const percent = value?.endsWith("%") ? Number(value.slice(0, -1)) : NaN;
  return <div className="op-meter">
    <span>{label}</span><b>{value || "待补"}</b>
    {Number.isFinite(percent) && percent >= 0 && percent <= 100 &&
      <progress aria-label={label} max="100" value={percent} />}
  </div>;
}

// 只接受宿主提取的 PNG/JPEG 字节。加载事件后仍可能解码失败，切换来源后不采信旧结果。
function usePhoto(src?: string) {
  const [result, setResult] = useState<{ src: string; ok: boolean }>();
  const request = useRef(0);
  useLayoutEffect(() => {
    setResult(undefined);
    return () => { request.current++; };
  }, [src]);
  const allowed = text(src) && (src.startsWith("data:image/png;base64,iVBORw0KGgo")
    || src.startsWith("data:image/jpeg;base64,/9j/") || src.startsWith("data:image/jpg;base64,/9j/"));
  const failed = src !== undefined && (!allowed || result?.src === src && !result.ok);
  const ready = allowed && result?.src === src && result.ok;
  const error = () => {
    request.current++;
    if (allowed) setResult({ src, ok: false });
  };
  const load = async (image: HTMLImageElement) => {
    if (!allowed || ready) return;
    const ticket = ++request.current;
    const current = () => request.current === ticket && image.isConnected;
    try {
      if (image.decode) await image.decode();
      if (current()) setResult({ src, ok: true });
    } catch {
      if (current()) error();
    }
  };
  return { src: allowed && !failed ? src : undefined, ready, failed, error, load };
}

function SlidePage({ slide, pictures }: { slide: Slide; pictures: ReactNode }) {
  const { fields: f, kind, title } = slide;
  const names = Array.from({ length: 8 }, (_, i) => "分项" + (i + 1)).filter(key => f[key + "名称"]);
  return <div className={"op-slide op-" + kind}>
    <h2>{title}</h2>
    {kind === "cover" && <>
      {f.项目 && !title.includes(f.项目) && <p>{f.项目}</p>}
      <p>{f.周期}</p>
      <svg aria-hidden="true" viewBox="0 0 240 240" fill="none" stroke="currentColor" strokeWidth="1.5">
        <path d="M5 220H235M20 220V82H85V24H166V128H220V220M85 82V220M166 128V220" />
        {[0,1,2,3,4,5,6,7,8].map(i => <path key={i} d={"M94 " + (44 + 19 * i) + "h62"} />)}
        {[0,1,2,3,4,5].map(i => <path key={i} d={"M29 " + (101 + 19 * i) + "h47"} />)}
        {[0,1,2,3].map(i => <path key={i} d={"M175 " + (147 + 19 * i) + "h36"} />)}
      </svg>
    </>}
    {kind === "overall" && <div className="op-progress-columns">
      <div><p>本期完成率</p><strong>{f.本期完成率 || "待补"}</strong>
        {["较上期","较计划"].map(key => <p key={key}>{key} <b className={f[key]?.startsWith("-") ? "op-alert" : ""}>{f[key] || "待补"}</b></p>)}
      </div>
      <div>{["上期完成率","本期完成率","计划完成率"].map(label => <Meter key={label} label={label} value={f[label]} />)}</div>
    </div>}
    {kind === "breakdown" && <div className="op-items">
      {names.map(key => <div className="op-item" key={key}><b>{f[key + "名称"]}</b>
        <span>权重 {f[key + "权重"] || "待补"}</span><Meter label="本期完成率" value={f[key + "完成率"]} /></div>)}
      {!names.length && <p>分项待补</p>}
    </div>}
    {kind === "photos" && <>
      {pictures}
      {f.缺项 && <p className="op-alert">{f.缺项}</p>}
    </>}
    {kind === "deviation" && <>
      <strong className={f.计划偏差?.startsWith("-") ? "op-alert" : "op-ok"}>{f.偏差说明 || "偏差说明待补"}</strong>
      <div className="op-deltas">{["计划偏差", "上期对比"].map(key => <p key={key}>{key}<b>{f[key] || "待补"}</b></p>)}</div>
    </>}
    {kind === "next_week" && <ol>{(f.下周安排 || "待补").split("；").filter(Boolean).map((line, i) => <li key={i}>{line}</li>)}</ol>}
    {f.补充说明 && <p className="op-page-note">{f.补充说明}</p>}
  </div>;
}

function Pager({ page, total, change }: { page: number; total: number; change: (page: number) => void }) {
  return <nav className="op-pager" aria-label="预览翻页">
    <button type="button" aria-label="上一页" disabled={page <= 1} onClick={() => change(page - 1)}>
      <svg aria-hidden="true" viewBox="0 0 20 20"><path d="m12.5 4-6 6 6 6" /></svg>
    </button>
    <span aria-live="polite" aria-atomic="true">
      {total <= 6 ? page : <input key={page} aria-label="跳转页码" type="number" min={1} max={total} defaultValue={page}
        title="输入页码后按回车跳转" onFocus={e => e.currentTarget.select()}
        onBlur={e => { e.currentTarget.value = String(page); }}
        onKeyDown={e => {
          if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
          e.preventDefault();
          const n = e.currentTarget.valueAsNumber;
          if (Number.isSafeInteger(n) && n >= 1 && n <= total) change(n);
          else e.currentTarget.value = String(page);
        }} />} / {total}
    </span>
    <button type="button" aria-label="下一页" disabled={page >= total} onClick={() => change(page + 1)}>
      <svg aria-hidden="true" viewBox="0 0 20 20"><path d="m7.5 4 6 6-6 6" /></svg>
    </button>
  </nav>;
}

export default function OfficePreview(props: OfficePreviewProps) {
  return <PreviewContent key={props.kind + "-" + props.revision} {...props} />;
}

function PreviewContent({ kind, preview, revision, page, onPageChange, onReadyChange, photos }: OfficePreviewProps) {
  const doc = useMemo(() => parse(kind, preview), [kind, preview]);
  const total = doc?.total ?? 1;
  const current = Number.isSafeInteger(page) ? Math.min(total, Math.max(1, page)) : 1;
  const sheet = doc?.format === "PPTX" ? doc.slides[3] : null;
  const first = usePhoto(sheet?.photos[0] ? photos?.[0] : undefined);
  const second = usePhoto(sheet?.photos[1] ? photos?.[1] : undefined);
  const pair = [first, second];
  const complete = sheet?.photos.length === 2 && sheet.fields.图片数量 === "2" && photos?.length === 2;
  const ready = !!doc && (doc.format === "PPTX" ? complete && first.ready && second.ready :
    doc.format === "XLSX" ? doc.net !== null : true);
  const reported = useRef<boolean | undefined>(undefined);
  useLayoutEffect(() => {
    if (onReadyChange && ready !== reported.current) {
      reported.current = ready;
      onReadyChange(ready);
    }
  }, [ready, onReadyChange]);
  const pictures = sheet && <div className="op-images">{pair.map((photo, i) => {
    const name = "现场照片 " + (i + 1);
    return <figure key={i}>
      {photo.src ? <img src={photo.src} alt={name} onLoad={e => void photo.load(e.currentTarget)} onError={photo.error} />
        : current === 4 && <p className="op-photo-missing">{name}{sheet.photos[i] ? " 暂无法预览" : " 待补"}</p>}
      {photo.src && current === 4 && <figcaption>{name}</figcaption>}
    </figure>;
  })}</div>;
  useEffect(() => {
    if (doc && current !== page) onPageChange(current);
  }, [doc, current, page, onPageChange]);

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (event.defaultPrevented || event.nativeEvent.isComposing || event.metaKey || event.altKey || event.ctrlKey || event.shiftKey) return;
    if (event.target !== event.currentTarget && !(event.target instanceof HTMLButtonElement)) return;
    const keys: Record<string, number> = { ArrowLeft: current - 1, ArrowRight: current + 1, PageUp: current - 1, PageDown: current + 1, Home: 1, End: total };
    const next = keys[event.key];
    if (typeof next !== "number") return;
    event.preventDefault();
    if (next !== current && next >= 1 && next <= total) onPageChange(next);
  }

  return <section className="office-preview" aria-label="结构化预览" data-testid="office-preview"
    tabIndex={0} onKeyDown={onKeyDown} aria-keyshortcuts="ArrowLeft ArrowRight PageUp PageDown Home End">
    <article className="op-paper" key={kind + "-" + revision + "-" + current}>
      {doc?.format === "XLSX" && <Ledger book={doc} page={current} change={onPageChange} />}
      {doc?.format === "DOCX" && <MinutesPage doc={doc} page={current} />}
      {doc?.format === "PPTX" && <SlidePage slide={doc.slides[current - 1]} pictures={pictures} />}
      {!doc && <div className="op-empty" role="status"><h2>无法安全预览</h2>
        <p>{["weekly", "recon", "minutes"].includes(kind) ? "没有完整的结构化内容，请重新选择原件生成草稿。" : "此文件不支持本地结构化预览，未读取外部内容。"}</p></div>}
    </article>
    {onReadyChange && sheet && current !== 4 && <div hidden>{pictures}</div>}
    {onReadyChange && sheet && !ready && <p className="op-alert" role="status">
      {pair.some(p => p.failed) ? "现场照片无法预览，请核对第 4 页并重新选择照片。" :
        complete ? "正在核对两张现场照片，载入完成后可继续。" : "周报需有两张可预览的现场照片，请等待载入或核对第 4 页。"}
    </p>}
    <div className="op-controls">
      <span>结构化预览</span>
      {doc && <Pager page={current} total={total} change={onPageChange} />}
      {doc && <span>{doc.format} · v{revision}</span>}
    </div>
  </section>;
}
