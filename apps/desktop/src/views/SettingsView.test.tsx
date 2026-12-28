import {it,expect,vi,beforeEach} from "vitest";
import {render,screen,fireEvent,waitFor} from "@testing-library/react";
import {invoke} from "@tauri-apps/api/core";
import SettingsView from "./SettingsView";
vi.mock("@tauri-apps/api/core",()=>({invoke:vi.fn()}));
const identity={tenant_id:"acme",subject:"staff",role:"工程",device_id:"desk",port:8787,expires_at:Date.now()+60000,scope:"paired"};
const props={identity:null,port:null,onPort:vi.fn(),onIdentity:vi.fn()};
beforeEach(()=>{vi.clearAllMocks();vi.mocked(invoke).mockImplementation((async(name:string)=>name==="workspace_info"?{data_root:"/tmp/trial"}:name==="pair_workspace"?identity:null) as typeof invoke);});
it("受管配对检查 JSON，口令不保存进网页存储",async()=>{
 render(<SettingsView {...props}/>);
 const input=screen.getByLabelText("配对信息");
 fireEvent.change(input,{target:{value:JSON.stringify({tenant_id:"acme",subject:"staff",device_id:"desk",public_key_hex:"a".repeat(64),pairing_code:"one-time-code"})}});
 fireEvent.click(screen.getByRole("button",{name:"连接企业服务"}));
 await waitFor(()=>expect(props.onIdentity).toHaveBeenCalledWith(identity));
 expect(JSON.stringify(localStorage)).not.toContain("one-time-code");
});
it("本机模型只能配置回环端口，拒绝无效值",async()=>{
 render(<SettingsView {...props}/>);
 fireEvent.change(screen.getByLabelText("模型端口"),{target:{value:"80"}});
 fireEvent.click(screen.getByRole("button",{name:"保存模型端口"}));
 expect(await screen.findByText(/1024/)).toBeTruthy();
 expect(props.onPort).not.toHaveBeenCalled();
});
it("企业使用指定的模型路线，不能填公网地址",async()=>{
 render(<SettingsView {...props} identity={identity}/>);
 await screen.findByText("/tmp/trial");
 expect(screen.queryByLabelText("模型端口")).toBeNull();
 expect(screen.getByText(/127.0.0.1:8787/)).toBeTruthy();
});
it("注销须再次确认且切回本机工作区",async()=>{
 render(<SettingsView {...props} identity={identity}/>);
 fireEvent.click(screen.getByRole("button",{name:"退出企业"}));
 expect(props.onIdentity).not.toHaveBeenCalled();
 fireEvent.click(screen.getByRole("button",{name:"确认退出"}));
 await waitFor(()=>expect(props.onIdentity).toHaveBeenCalledWith(null));
});

it("离线切换需确认，按当前会话换取受限的新授权",async()=>{
 const result={...identity,offline:true,scope:"offline-paired"};
 vi.mocked(invoke).mockImplementation((async(name:string)=>name==="enter_offline_workspace"?result:{data_root:"/tmp/trial"}) as typeof invoke);
 render(<SettingsView {...props} identity={identity}/>);
 fireEvent.click(screen.getByRole("button",{name:"申请离线工作"}));
 expect(invoke).not.toHaveBeenCalledWith("enter_offline_workspace",expect.anything());
 fireEvent.click(screen.getByRole("button",{name:"确认切换离线"}));
 await waitFor(()=>expect(props.onIdentity).toHaveBeenCalledWith(result));
 expect(invoke).toHaveBeenCalledWith("enter_offline_workspace",{scope:"paired"});
});
it("离线导入撤权介质只提交给宿主，验签失败保留会话，成功后退出",async()=>{
 const identity2={...identity,offline:true,scope:"offline"};
 render(<SettingsView {...props} identity={identity2}/>);
 expect(screen.queryByText(/127.0.0.1/)).toBeNull();
 expect(screen.queryByRole("button",{name:"申请离线工作"})).toBeNull();
 const field=screen.getByLabelText("撤权介质");
 const apply=screen.getByRole("button",{name:"核验并执行撤权"});
 expect((apply as HTMLButtonElement).disabled).toBe(true);
 vi.mocked(invoke).mockRejectedValueOnce("签名或时效不符");
 fireEvent.change(field,{target:{value:"expired"}});
 fireEvent.click(apply);
 expect(await screen.findByRole("alert")).toHaveProperty("textContent","签名或时效不符");
 expect(props.onIdentity).not.toHaveBeenCalled();
 vi.mocked(invoke).mockResolvedValueOnce(7);
 fireEvent.change(field,{target:{value:"signed-media"}});
 fireEvent.click(apply);
 await waitFor(()=>expect(props.onIdentity).toHaveBeenCalledWith(null));
 expect(invoke).toHaveBeenCalledWith("import_revocation",{scope:"offline",media:"signed-media"});
 expect(JSON.stringify(localStorage)).not.toContain("signed-media");
});
