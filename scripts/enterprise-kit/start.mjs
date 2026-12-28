// 本文件由构建脚本嵌入本次清单摘要。只有核对所有业务文件后才能加载企业模块。
import {createHash} from "node:crypto";
import {once} from "node:events";
import {lstat, mkdir, readFile, realpath, writeFile, readdir} from "node:fs/promises";
import {homedir} from "node:os";
import {dirname, join, isAbsolute, relative, resolve, sep} from "node:path";
import {createInterface} from "node:readline";
import {fileURLToPath} from "node:url";

const root=dirname(fileURLToPath(import.meta.url));
const manifestHash="KIT_MANIFEST_SHA256";
const hash=bytes=>createHash("sha256").update(bytes).digest("hex");
const product="rh-enterprise-kit-v1";
const env=process.env;
class StartupError extends Error {}
function verify(ok,message) { if (!ok) throw new StartupError(message); }
const badPackage="程序包文件缺失或已变化，请核对 ZIP 摘要并重新完整解压。";
const badState="试用数据目录或身份绑定异常。请保留原目录，核对原企业、签名配置与双库备份。";

async function existing(path) {
  try { return await lstat(path); }
  catch (error) { if(error.code==="ENOENT") return null; throw error; }
}

async function bundledFile(rel) {
  let path=root;
  for (const name of rel.split("/")) {
    path=join(path,name);
    const info=await existing(path);
    verify(info && !info.isSymbolicLink(),badPackage);
  }
  verify((await lstat(path)).isFile(),badPackage);
  return readFile(path);
}

async function checkPackage() {
  const data=await bundledFile("kit-files.json");
  verify(hash(data)===manifestHash,badPackage);
  const info=JSON.parse(data.toString("utf8"));
  verify(info.product===product,badPackage);
  for(const [name,expected] of Object.entries(info.files)) {
    verify(hash(await bundledFile(name))===expected,badPackage);
  }
}

function config() {
  verify(process.versions.node.split(".")[0]==="24","请使用桌面试用版随附的 Node.js 24 或已有的 Node.js 24。");
  verify(!env.RH_DATABASE && !env.RH_PG_SERVICE && !env.RH_SIGNING_KEY_PEM &&
    (!env.RH_MODE || env.RH_MODE==="trial") && (!env.HOST || env.HOST==="127.0.0.1"),
    "请使用独立试用环境，移除外部数据库、演示模式、外部私钥或非回环监听配置。");
  verify(/^[A-Za-z0-9_-]{1,100}$/.test(env.RH_TENANT_ID??""),"请在受控环境设置 RH_TENANT_ID 企业编号。");
  verify(/^[A-Za-z0-9_-]{32,256}$/.test(env.ADMIN_TOKEN??"") &&
    /^[A-Za-z0-9_+-]{32,256}$/.test(env.RH_SIGNING_PASSPHRASE??"") && env.ADMIN_TOKEN!==env.RH_SIGNING_PASSPHRASE,
    "请分别通过受控环境提供 ADMIN_TOKEN 与 RH_SIGNING_PASSPHRASE，勿把凭据写入脚本。");
  const port=Number(env.PORT??"8787");
  verify(Number.isInteger(port) && port>=0 && port<=65535,"请核对本机端口设置。");
  const base=env.RH_KIT_DATA_HOME || (process.platform==="win32" ? env.LOCALAPPDATA :
    process.platform==="darwin" ? join(homedir(),"Library","Application Support") : join(homedir(),".local","share"));
  verify(base && isAbsolute(base),"请使用本机绝对数据路径。");
  return {port,base:resolve(base),tenantId:env.RH_TENANT_ID};
}

async function localStore(base,tenantId) {
  const tenantHash=hash(tenantId);
  const area=join(base,"Ronghe-Enterprise-Kit");
  const directory=join(area,"tenant-"+tenantHash.slice(0,16));
  const outside=path=>{
    const diff=relative(root,path);
    return isAbsolute(diff) || diff===".." || diff.startsWith(".."+sep);
  };
  verify(outside(directory),badState);
  await mkdir(base,{recursive:true,mode:0o700});
  verify(outside(await realpath(base)) && !(await lstat(base)).isSymbolicLink(),badState);
  for(const path of [area,directory]) {
    const prior=await existing(path);
    if (prior) verify(prior.isDirectory()&&!prior.isSymbolicLink(),badState);
    else await mkdir(path,{mode:0o700});
    const info=await lstat(path);
    verify(info.isDirectory()&&!info.isSymbolicLink()&&outside(await realpath(path)),badState);
    if (process.platform!=="win32") verify((info.mode & 0o077)===0,badState);
  }
  const marker=join(directory,"instance.json");
  const database=join(directory,"enterprise.db");
  const prior=await existing(marker);
  if (!prior) {
    verify((await readdir(directory)).length===0 && !env.RH_SIGNING_EXPECTED_PUBLIC_KEY,badState);
    return {database,marker,tenantHash};
  }
  verify(prior.isFile() && (await existing(database))?.isFile() && (await existing(database+".journal.db"))?.isFile(),badState);
  const stored=JSON.parse(await readFile(marker,"utf8"));
  verify(stored.product===product && stored.tenantHash===tenantHash && typeof stored.publicFingerprint==="string",badState);
  return {database,marker,tenantHash,expected:stored.publicFingerprint};
}

async function start() {
  const {port,base,tenantId}=config();
  await checkPackage();
  const {createEnterpriseServer}=await import("./services/enterprise-server/src/app.mjs");
  const {SigningError}=await import("./services/enterprise-server/src/signing.mjs");
  const {StorageError}=await import("./services/enterprise-server/src/database.mjs");
  const storage=await localStore(base,tenantId);
  let ctx;
  try {
    ctx=createEnterpriseServer({
      mode:"trial",tenantId,database:storage.database,adminToken:env.ADMIN_TOKEN,
      signingPassphrase:env.RH_SIGNING_PASSPHRASE,expectedPublicKey:env.RH_SIGNING_EXPECTED_PUBLIC_KEY,
      modelEndpoint:env.RH_MODEL_ENDPOINT,modelName:env.RH_MODEL_NAME,timeoutMs:Number(env.RH_MODEL_TIMEOUT_MS??"60000"),
    });
    await ctx.ready;
    const publicFingerprint=hash(ctx.publicKeyHex);
    if (storage.expected) verify(storage.expected===publicFingerprint,badState);
    else await writeFile(storage.marker,JSON.stringify({product,tenantHash:storage.tenantHash,publicFingerprint})+"\n",
      {flag:"wx",mode:0o600});
    ctx.server.listen(port,"127.0.0.1");
    await once(ctx.server,"listening");
  } catch (error) {
    if (ctx) await ctx.close();
    if (error instanceof SigningError || error instanceof StorageError) throw new StartupError(error.message);
    if (error?.code==="EADDRINUSE") throw new StartupError("端口已被占用，请检查是否已启动本机服务。");
    throw error;
  }
  const input=createInterface({input:process.stdin,terminal:false});
  let stopping=false;
  function stop() {
    if (stopping) return;
    stopping=true;
    input.close();
    ctx.server.close(async()=>{
      try { await ctx.close(); console.log("企业服务已停止。试用数据保留在独立目录。"); }
      catch { process.exitCode=1; console.error("未能确认存储关闭，请核对原双库后再启动。"); }
    });
  }
  input.on("line",text=>{if(text.trim().toLowerCase()==="stop")stop();});
  process.once("SIGINT",stop);
  process.once("SIGTERM",stop);
  console.log("本机企业管理台 http://127.0.0.1:"+ctx.server.address().port+"/admin/");
  console.log("输入 stop 并回车可停止服务。请勿在此窗口输入凭据。");
}

try { await start(); }
catch (error) {
  process.exitCode=1;
  console.error(error instanceof StartupError ? error.message : "配套服务启动失败，请核对数据目录、权限、模型设置和实例运行状态。");
}
