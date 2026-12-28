// 仅使用现成 psql，一条长连接对应一个单企业试用实例。
// SQL 来自本仓库常量；动态值在 stdin 中按类型编码，不进 CLI 参数和日志。
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { randomUUID } from "node:crypto";

function bind(sql, args) {
  const parts = sql.split("?");
  if (parts.length !== args.length + 1) throw new Error("SQL 参数数量不符");
  let out = parts.shift();
  for (const arg of args) {
    if (arg === null) out += "NULL";
    else if (Number.isSafeInteger(arg)) out += String(arg);
    else if (typeof arg === "string") {
      out += "convert_from(decode('" + Buffer.from(arg).toString("base64") + "','base64'),'UTF8')";
    } else throw new Error("SQL 参数类型不支持");
    out += parts.shift();
  }
  return out;
}

export class PostgresChannelError extends Error {
  constructor() {
    super("PostgreSQL 通道中断。服务已冻结，请检查连接和独立流水后重启。");
  }
}

export function connectPostgres({ service, testContainer, testDatabase }) {
  const env = { PATH: process.env.PATH, PGCLIENTENCODING: "UTF8", PGCONNECT_TIMEOUT: "5" };
  const cmd = testContainer ? "docker" : "psql";
  const args = [];
  if (testContainer) {
    // 隔离测试只允许由本仓库脚本创建的专用无网容器。
    if (!/^rh-trial-qa-[a-f0-9]{16}$/.test(testContainer)) throw new Error("无效测试容器");
    env.HOME = process.env.HOME;
    if (!["rh_test","rh_restored"].includes(testDatabase)) throw new Error("无效演练数据库");
    args.push("exec","-i",testContainer,"psql","-U","rh_test","-d",testDatabase);
  } else {
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(service ?? "")) throw new Error("请指定 PostgreSQL 专用服务名");
    env.PGSERVICE = service;
    env.HOME = process.env.HOME;
    if (process.env.PGSERVICEFILE) env.PGSERVICEFILE = process.env.PGSERVICEFILE;
  }
  args.push("-X","-qAtw","-v","ON_ERROR_STOP=1");
  const child = spawn(cmd, args, { env, stdio:["pipe","pipe","ignore"], windowsHide:true });
  const lines = createInterface({ input:child.stdout, crlfDelay:Infinity });
  let waiting;
  let broken = false;
  const fail = () => {
    broken = true;
    waiting?.reject(new PostgresChannelError());
    waiting = null;
  };
  child.on("error",fail);
  child.on("exit",fail);
  child.stdin.on("error",fail);
  lines.on("line",line=>{
    if (!waiting) return;
    if (line === waiting.end) {
      const done=waiting;
      waiting=null;
      done.resolve(done.rows);
    } else if (line.trim()) {
      try { waiting.rows.push(JSON.parse(line)); }
      catch { fail(); child.kill(); }
    }
  });

  function send(sql) {
    if (broken || waiting) return Promise.reject(new PostgresChannelError());
    const end = "rh-" + randomUUID();
    const timer = setTimeout(() => { fail(); child.kill(); }, 10_000);
    return new Promise((resolve, reject) => {
      waiting = { resolve,reject,end,rows:[] };
      child.stdin.write(sql + ";\n\\echo " + end + "\n");
    }).finally(()=>clearTimeout(timer));
  }
  const all = (sql, ...args) => send("SELECT row_to_json(t) FROM ("+bind(sql,args)+") t");
  let first = true;
  const db = {
    name:"postgresql",
    async begin() {
      if (first) {
        first = false;
        await send("SET search_path TO public; SET statement_timeout TO 5000; SET lock_timeout TO 3000; SET idle_in_transaction_session_timeout TO 10000");
        const [lock] = await send("SELECT json_build_object('ok',pg_try_advisory_lock(20261228,36),'prior',EXISTS(SELECT 1 FROM pg_catalog.pg_tables WHERE schemaname NOT IN ('pg_catalog','information_schema')))");
        if (!lock?.ok) throw new Error("已有企业服务连接此专用数据库");
        db.exists = lock.prior;
      }
      return send("BEGIN");
    },
    commit:()=>send("COMMIT"),
    rollback:()=>send("ROLLBACK"),
    columns:()=>all(`SELECT table_schema AS area,table_name AS name,column_name AS field
      FROM information_schema.columns JOIN information_schema.tables
        USING (table_catalog,table_schema,table_name)
      WHERE table_schema IN ('public','journal') AND table_type='BASE TABLE'
      ORDER BY table_schema,table_name,ordinal_position`),
    run:(sql,...args)=>send(bind(sql,args)),
    all,
    one:async (sql,...args)=>(await all(sql,...args))[0],
    async close() {
      if (child.exitCode !== null || child.signalCode !== null || !child.pid) return;
      const exited = new Promise(resolve=>child.once("exit",resolve));
      child.stdin.end();
      const timer=setTimeout(()=>child.kill(),1000);
      await exited.finally(()=>clearTimeout(timer));
    },
  };
  return db;
}
