// T36 仅操作本测试新建的双库。结构缺失时保留业务数据原样，不能误建空表。
import assert from "node:assert/strict";
import {test} from "node:test";
import {DatabaseSync} from "node:sqlite";
import {mkdtemp,rm} from "node:fs/promises";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {spawnSync} from "node:child_process";
import {fileURLToPath} from "node:url";
import {createEnterpriseServer} from "../src/app.mjs";
import {randomToken} from "../src/crypto.mjs";

async function trial(t) {
  const dir=await mkdtemp(join(tmpdir(),"rh-schema-"));
  t.after(()=>rm(dir,{recursive:true,force:true}));
  const database=join(dir,"trial.db");
  const options={mode:"trial",tenantId:"schema-qa",adminToken:randomToken("qa"),
    signingPassphrase:randomToken("signing"),database};
  async function start() {
    const ctx=createEnterpriseServer(options);
    try { await ctx.ready; } finally { await ctx.close(); }
  }
  function db(work) {
    const connection=new DatabaseSync(database);
    try {
      connection.prepare("ATTACH DATABASE ? AS journal").run(database+".journal.db");
      return work(connection);
    } finally {connection.close();}
  }
  await start();
  return {db,start,options};
}

const tables=[
  ["rh_profile","企业标识"],["rh_users","成员"],["rh_devices","设备"],
  ["rh_catalog","技能目录"],["rh_roles","岗位策略"],["rh_signer_pin","签名绑定"],
  ["rh_skill_targets","试投"],["journal.rh_register","流水登记"],
  ["journal.rh_changes","策略变更"],["journal.rh_ledger","计费流水"],
  ["journal.rh_audit","审计记录"],["journal.rh_signer","签名记录"],
  ["journal.rh_declines","未受理记录"],
];
for(const [table,label] of tables) test("T36 缺少"+label+"时拒绝启动并保持旧库原状",async t=>{
  const {db,start}=await trial(t);
  const schema=table.startsWith("journal.")?"journal":"main";
  const name=table.split(".").at(-1);
  db(c=>c.exec("ALTER TABLE "+table+" RENAME TO qa_prior"));
  await assert.rejects(start,error=>error.message.includes(label)&&error.message.includes("完整快照"));
  db(c=>{
    const count=c.prepare("SELECT COUNT(*) AS n FROM "+schema+".sqlite_schema WHERE name=?");
    assert.equal(count.get(name).n,0);
    assert.equal(count.get("qa_prior").n,1);
  });
});

test("T36 缺少旧版必需列时拒绝迁移，后续版本的表与版本号均不得提前写入",async t=>{
  const {db,start}=await trial(t);
  db(c=>c.exec("ALTER TABLE rh_catalog RENAME COLUMN paused TO qa_prior; ALTER TABLE rh_skill_targets RENAME TO qa_v3; UPDATE rh_profile SET revision=2;"));
  await assert.rejects(start,/技能目录/);
  db(c=>{
    assert.equal(c.prepare("SELECT revision FROM rh_profile").get().revision,2);
    assert.equal(c.prepare("SELECT COUNT(*) AS n FROM sqlite_schema WHERE name='rh_skill_targets'").get().n,0);
  });
});

test("T36 同名视图不能替代需要持久化的未受理记录表",async t=>{
  const {db,start}=await trial(t);
  db(c=>c.exec("ALTER TABLE journal.rh_declines RENAME TO qa_prior; CREATE VIEW journal.rh_declines AS SELECT * FROM qa_prior;"));
  await assert.rejects(start,/未受理记录/);
});

test("T36 列名相同但顺序不符时阻止按位置写入错误岗位",async t=>{
  const {db,start}=await trial(t);
  db(c=>c.exec("ALTER TABLE rh_roles RENAME TO qa_prior; CREATE TABLE rh_roles(config TEXT NOT NULL,role TEXT PRIMARY KEY);"));
  await assert.rejects(start,/岗位策略/);
});

test("T36 启动入口输出固定的恢复提示，不带库路径、签名材料、SQL 和底层错误",async t=>{
  const {db,options}=await trial(t);
  db(c=>c.exec("ALTER TABLE journal.rh_declines RENAME COLUMN reason TO qa_private_column"));
  const cli=fileURLToPath(new URL("../src/server.mjs",import.meta.url));
  const result=spawnSync(process.execPath,[cli],{encoding:"utf8",timeout:5000,windowsHide:true,
    env:{PORT:"0",RH_TENANT_ID:options.tenantId,ADMIN_TOKEN:options.adminToken,RH_DATABASE:options.database,
      RH_SIGNING_PASSPHRASE:options.signingPassphrase}});
  assert.equal(result.status,1);
  assert.equal(result.stdout,"");
  for(const value of [options.tenantId,options.adminToken,options.signingPassphrase,options.database,
    "qa_private_column","SELECT ","rh_declines","no such","Error:"]) assert.ok(!result.stderr.includes(value));
  assert.ok(result.stderr.includes("未受理记录")&&result.stderr.includes("完整快照"));
});
