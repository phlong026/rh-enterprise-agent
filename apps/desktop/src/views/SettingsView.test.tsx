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
