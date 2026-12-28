import {test} from "node:test";
import assert from "node:assert/strict";
import {DatabaseSync} from "node:sqlite";
import {mkdtemp,readFile,rm} from "node:fs/promises";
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
  return {open,migrate};
}

test("T33 v2 升级至 v3 原位保留企业、公钥、停发状态和原账，重启不清空试投",async t=>{
  const {open,migrate}=await legacy(t);
  await migrate();
  const db=open();
  try{
    assert.equal(db.prepare("SELECT revision FROM rh_profile").get().revision,3);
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
