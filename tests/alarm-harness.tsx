import React, { useState } from "react";
import { createRoot } from "react-dom/client";
import SettingsDialog from "../src/SettingsDialog";
import { AlarmProvider, AlarmStatus } from "../src/alarms";
import "../src/App.css";
function Harness() {
  const [open,setOpen]=useState(true);
  return <AlarmProvider><AlarmStatus /><button onClick={()=>setOpen(true)}>打开设置</button>{open && <SettingsDialog
    data={null} busy={false} storagePending={false} theme="#486b48" themeError="" background="white" onBackground={()=>{}}
    error="" message="" externalChange={false} onTheme={()=>{}} onClose={()=>setOpen(false)} change={async()=>true} onPending={()=>{}}
  />}</AlarmProvider>;
}
createRoot(document.getElementById("root")!).render(<React.StrictMode><Harness /></React.StrictMode>);
