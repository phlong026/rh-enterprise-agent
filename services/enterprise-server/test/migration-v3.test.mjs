import {test} from "node:test";
import assert from "node:assert/strict";
import {DatabaseSync} from "node:sqlite";
import {mkdtemp,readFile,rm,copyFile} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {createEnterpriseServer} from "../src/app.mjs";
import {generateEd25519Keypair,randomToken} from "../src/crypto.mjs";

async function legacy(t){
  const folder=await mkdtemp(join(tmpdir(),"rh-v3-migrate-"));
  t.after(()=>rm(folder,{recursive:true,force:true}));
  const database=join(folder,"trial.db"),keypair=generateEd25519Keypair();
  const open=()=>{
    const db=new DatabaseSync(database);
    db.prepare("ATTACH DATABASE ? AS journal").run(database+".journal.db");
    return db;
  };
  const db=open();
  try{
    for(const file of ["trial-v1.sql","trial-v2.sql"])db.exec(await readFile(new URL("../deploy/"+file,import.meta.url),"utf8"));
    db.exec("INSERT INTO rh_profile VALUES(1,'qa','fixture',2,2); INSERT INTO journal.rh_register VALUES(1,'qa','fixture',2,50000,49900,0)");
    db.prepare("INSERT INTO rh_signer_pin VALUES(1,'fixture',?)").run(keypair.publicKeyHex);
    db.prepare("INSERT INTO journal.rh_signer VALUES(1,'fixture',?,NULL)").run(keypair.publicKeyHex);
    db.exec("INSERT INTO rh_users VALUES('member','测试','工程',1); INSERT INTO rh_devices VALUES('desktop','member',1);");
    db.prepare("INSERT INTO journal.rh_changes VALUES(2,'member',?,1)").run(JSON.stringify({subject:"member",device_id:"desktop",role:"工程",department:"测试"}));
    db.exec("INSERT INTO journal.rh_ledger VALUES('order','member','local-llama','test','settled',100,100,'trial-flat-v1',NULL,NULL,1)");
  }finally{db.close();}
  const migrate=async()=>{
    const ctx=createEnterpriseServer({mode:"trial",database,keypair,tenantId:"qa",adminToken:randomToken("admin")});
    try{await ctx.ready;assert.equal(ctx.publicKeyHex,keypair.publicKeyHex);}
    finally{await ctx.close();}
  };
  return {open,migrate,database};
}

test("T33 v2 经 v3 升级至 v4 仍保留企业、公钥、停发状态和原账，重启不清空试投",async t=>{
  const {open,migrate}=await legacy(t);
  await migrate();
  const db=open();
  try{
    assert.equal(db.prepare("SELECT revision FROM rh_profile").get().revision,4);
    assert.equal(db.prepare("SELECT COUNT(*) AS n FROM rh_skill_targets").get().n,0);
    db.exec("INSERT INTO rh_skill_targets VALUES('member','','s-weekly','1.0.0'); INSERT INTO rh_skill_targets VALUES('member','desktop','s-weekly','2.0.0')");
    assert.throws(()=>db.exec("INSERT INTO rh_skill_targets VALUES('member','desktop','s-weekly','1.0.0')"),/UNIQUE/);
  }finally{db.close();}
  await migrate();
  const reopened=open();
  try{
    assert.equal(reopened.prepare("SELECT COUNT(*) AS n FROM rh_skill_targets").get().n,2);
    assert.equal(reopened.prepare("SELECT COUNT(*) AS n FROM rh_users WHERE active=1").get().n,1);
    assert.equal(reopened.prepare("SELECT COUNT(*) AS n FROM rh_devices WHERE active=1").get().n,1);
    assert.equal(reopened.prepare("SELECT cost FROM journal.rh_ledger WHERE request_id='order'").get().cost,100);
    assert.deepEqual({...reopened.prepare("SELECT seq,remaining,online FROM journal.rh_register").get()},{seq:2,remaining:49900,online:0});
  }finally{reopened.close();}
});

test("T33 版本迁移与旧账核验同事务，核验失败回滚且缺失试投表时不静默重建",async t=>{
  const {open,migrate}=await legacy(t);
  const db=open();
  try{db.exec("UPDATE journal.rh_register SET remaining=0");}finally{db.close();}
  await assert.rejects(migrate,/流水/);
  const broken=open();
  try{
    assert.equal(broken.prepare("SELECT revision FROM rh_profile").get().revision,2);
    assert.equal(broken.prepare("SELECT COUNT(*) AS n FROM sqlite_schema WHERE name='rh_skill_targets'").get().n,0);
    broken.exec("UPDATE journal.rh_register SET remaining=49900; UPDATE rh_profile SET revision=3");
  }finally{broken.close();}
  await assert.rejects(migrate,/流水|试投/);
});

test("AC30B v3 冷备升级与回退演练，恢复旧主库保留独立拒收凭证，v4 缺表停止启动",async t=>{
  const {open,migrate,database}=await legacy(t);
  const db=open();
  try{
    db.exec(await readFile(new URL("../deploy/trial-v3.sql",import.meta.url),"utf8"));
    db.exec("UPDATE rh_profile SET revision=3; INSERT INTO rh_skill_targets VALUES('member','','s-minutes','1.0.0')");
  }finally{db.close();}
  for(const suffix of ["",".journal.db"])await copyFile(database+suffix,database+suffix+".v3");
  const broken=open();
  try{broken.exec("UPDATE journal.rh_register SET remaining=0");}finally{broken.close();}
  await assert.rejects(migrate,/流水/);
  const after=open();
  try{
    assert.equal(after.prepare("SELECT revision FROM rh_profile").get().revision,3);
    assert.equal(after.prepare("SELECT COUNT(*) AS n FROM journal.sqlite_schema WHERE name='rh_declines'").get().n,0);
  }finally{after.close();}
  for(const suffix of ["",".journal.db"])await copyFile(database+suffix+".v3",database+suffix);
  await migrate();
  const upgraded=open();
  try{
    assert.equal(upgraded.prepare("SELECT revision FROM rh_profile").get().revision,4);
    assert.equal(upgraded.prepare("SELECT COUNT(*) AS n FROM journal.rh_declines").get().n,0);
    assert.equal(upgraded.prepare("SELECT skill_id FROM rh_skill_targets").get().skill_id,"s-minutes");
    assert.deepEqual({...upgraded.prepare("SELECT seq,remaining,online FROM journal.rh_register").get()},{seq:2,remaining:49900,online:0});
    assert.equal(upgraded.prepare("SELECT cost FROM journal.rh_ledger WHERE request_id='order'").get().cost,100);
    addDecline(upgraded,1,1);
  }finally{upgraded.close();}
  await copyFile(database+".v3",database);
  await migrate();
  const restored=open();
  try{
    assert.equal(restored.prepare("SELECT reason FROM journal.rh_declines").get().reason,"frozen");
    restored.exec("DROP TABLE journal.rh_declines");
  }finally{restored.close();}
  await assert.rejects(migrate,/未受理/);
});

function addDecline(db,id,time) {
  // 真实服务在同一事务内各写一行。并发拒收的时间戳允许相同。
  db.exec("BEGIN");
  db.prepare("INSERT INTO journal.rh_declines VALUES(?,?,?,?,?,?)").run(
    String(id).repeat(64),"2".repeat(64),"local-llama","3".repeat(64),"frozen",time);
  db.prepare("INSERT INTO journal.rh_audit VALUES(?,?,?,?)").run(id,time,"gateway.not_accepted","qa-"+id);
  db.exec("COMMIT");
}

for (const [label,damage] of [
  ["丢表","ALTER TABLE journal.rh_declines RENAME TO qa_saved"],
  ["空表","DELETE FROM journal.rh_declines"],
  ["部分丢失","DELETE FROM journal.rh_declines WHERE request_hash LIKE '1%'"],
  ["时点不符","UPDATE journal.rh_declines SET ts=2 WHERE request_hash LIKE '1%'"],
  ["丢审计","DELETE FROM journal.rh_audit WHERE event='gateway.not_accepted'"],
]) test("T36 v3 主库配新流水，拒收记录"+label+"时停止升级并保留现场",async t=>{
  const {open,migrate,database}=await legacy(t);
  const base=open();
  try {
    base.exec(await readFile(new URL("../deploy/trial-v3.sql",import.meta.url),"utf8"));
    base.exec("UPDATE rh_profile SET revision=3");
  } finally {base.close();}
  await copyFile(database,database+".v3");
  await migrate();
  const newer=open();
  try {
    addDecline(newer,1,1);
    addDecline(newer,2,1);
  } finally {newer.close();}
  await migrate();
  await copyFile(database+".v3",database);
  const damaged=open();
  try { damaged.exec(damage); } finally {damaged.close();}
  await assert.rejects(migrate,/未受理记录/);
  const after=open();
  try {
    assert.equal(after.prepare("SELECT revision FROM rh_profile").get().revision,3);
    const tables=after.prepare("SELECT count(*) AS n FROM journal.sqlite_schema WHERE name='rh_declines'").get().n;
    assert.equal(tables,label==="丢表"?0:1);
    assert.equal(after.prepare("SELECT remaining FROM journal.rh_register").get().remaining,49_900);
  } finally {after.close();}
});
