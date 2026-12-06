async (browserPage) => {
 const context=await browserPage.context().browser().newContext({viewport:{width:1100,height:900},timezoneId:'Asia/Shanghai'});
 const page=await context.newPage();page.setDefaultTimeout(6000);const errors=[];page.on('pageerror',error=>errors.push(error.message));
 const check=(value,message)=>{if(!value)throw Error(message);};let stage='setup';
 try{
  await page.addInitScript(()=>{
   window.isTauri=true;let id=0;const callbacks=new Map(),listeners=new Map();
   const saved=localStorage.getItem('qa-alarm-settings');
   const state=saved?JSON.parse(saved):{revision:0,alarms:[],ringing:[],nextRings:[],error:null};
   window.qaAlarmState=state;window.qaAlarmCalls=[];window.qaCancelPicker=false;
   const emit=()=>{for(const callback of listeners.values())callback({event:'alarms-changed',id:0,payload:null});};
   window.qaRing=(alarmId)=>{const alarm=state.alarms.find(a=>a.id===alarmId);state.ringing=[{id:alarm.id,name:alarm.name,preview:false,until:new Date(Date.now()+30000).toISOString()}];emit();};
   window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},transformCallback:callback=>{callbacks.set(++id,callback);return id;},unregisterCallback:callback=>callbacks.delete(callback),invoke:async(cmd,args)=>{
    window.qaAlarmCalls.push({cmd,args});
    if(cmd==='plugin:event|listen'){const token=++id;if(args.event==='alarms-changed')listeners.set(token,callbacks.get(args.handler));return token;}
    if(cmd==='plugin:event|unlisten'){listeners.delete(args.eventId);return;}
    if(cmd==='storage_info')return {defaultFolder:'/test',liveFolder:'/test',backupFolder:'/test/backups',custom:false,setupRequired:false};
    if(cmd==='load_alarms')return structuredClone(state);
    if(cmd==='choose_alarm_music')return window.qaCancelPicker?null:{path:'/Users/test/Music/音乐 with spaces.mp3',name:'音乐 with spaces.mp3'};
    if(cmd==='save_alarms'){
     if(window.qaFailNextSave){window.qaFailNextSave=false;throw '音乐文件无法读取，请重新选择本地文件。';}
     if(args.expectedRevision!==state.revision)throw Error('闹钟设置已更新，请刷新后重试。');
     if(args.alarms.some(a=>a.mode==='interval'&&a.durationSeconds>a.intervalMinutes*60))throw Error('持续时间不能超过响铃间隔。');
     state.alarms=structuredClone(args.alarms);state.revision++;state.nextRings=state.alarms.filter(a=>a.enabled).map(a=>({id:a.id,at:new Date(Date.now()+60000).toISOString()}));
     state.ringing=state.ringing.filter(r=>r.preview||state.alarms.some(a=>a.id===r.id&&a.enabled));
     localStorage.setItem('qa-alarm-settings',JSON.stringify({...state,ringing:[]}));emit();return structuredClone(state);
    }
    if(cmd==='preview_alarm'){state.ringing=[{id:'preview',name:'音乐试听',preview:true,until:new Date(Date.now()+10000).toISOString()}];emit();return structuredClone(state);}
    if(cmd==='clear_alarm_error'){state.error=null;emit();return structuredClone(state);}
    if(cmd==='stop_alarms'){state.ringing=state.ringing.filter(r=>args.id&&r.id!==args.id);state.error=null;emit();return structuredClone(state);}
    throw Error('Unexpected command '+cmd);
   }};
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}};
  });
  await page.goto('http://127.0.0.1:1420/tests/alarm-harness.html');
  await page.getByRole('tab',{name:'闹钟',exact:true}).click();
  await page.getByRole('button',{name:'添加闹钟',exact:true}).click();
  check(await page.getByRole('button',{name:'关闭设置',exact:true}).isDisabled(),'editing protects unsaved settings');
  await page.getByRole('textbox',{name:'闹钟名称',exact:true}).fill('工作间隔提醒');
  await page.getByRole('button',{name:'选择本地音乐',exact:true}).click();
  await page.getByText('音乐 with spaces.mp3',{exact:true}).waitFor();
  await page.getByRole('button',{name:'试听 10 秒',exact:true}).click();
  await page.getByRole('button',{name:'停止试听',exact:true}).click();
  await page.waitForFunction(()=>window.qaAlarmState.ringing.length===0);
  stage='validation';
  await page.getByRole('spinbutton',{name:'响铃间隔（分钟）',exact:true}).fill('1');
  await page.getByRole('spinbutton',{name:'每次持续时间（秒）',exact:true}).fill('90');
  await page.getByRole('button',{name:'保存闹钟',exact:true}).click();await page.getByText('持续时间不能超过响铃间隔。',{exact:true}).waitFor();
  check(await page.evaluate(()=>window.qaAlarmState.alarms.length)===0,'invalid input cannot save');
  await page.getByRole('spinbutton',{name:'响铃间隔（分钟）',exact:true}).fill('45');
  await page.getByRole('spinbutton',{name:'每次持续时间（秒）',exact:true}).fill('20');
  await page.getByLabel('开始响铃',{exact:true}).fill('22:00');
  await page.getByLabel('结束时间',{exact:true}).fill('02:00');
  await page.getByRole('checkbox',{name:'星期六',exact:true}).uncheck();await page.getByRole('checkbox',{name:'星期日',exact:true}).uncheck();
  await page.evaluate(()=>window.qaFailNextSave=true);
  await page.getByRole('button',{name:'保存闹钟',exact:true}).click();
  await page.getByText('音乐文件无法读取，请重新选择本地文件。',{exact:true}).waitFor();
  check(await page.getByRole('textbox',{name:'闹钟名称',exact:true}).inputValue()==='工作间隔提醒','failed native save preserves the draft');
  await page.getByRole('button',{name:'保存闹钟',exact:true}).click();
  await page.getByRole('button',{name:'编辑 工作间隔提醒',exact:true}).waitFor();
  check(await page.evaluate(()=>window.qaAlarmState.alarms[0].intervalMinutes)===45,'interval saved');
  check(await page.evaluate(()=>window.qaAlarmState.alarms[0].weekdays.length)===5,'weekdays saved');
  await page.screenshot({path:'output/playwright/ndaka-alarms.png'});
  stage='ring and stop';
  await page.evaluate(()=>window.qaRing(window.qaAlarmState.alarms[0].id));
  await page.getByRole('button',{name:'停止本次响铃',exact:true}).click();
  check(await page.evaluate(()=>window.qaAlarmState.alarms[0].enabled),'stop current occurrence keeps future alarms enabled');
  await page.getByRole('checkbox',{name:'启用 工作间隔提醒',exact:true}).uncheck();
  await page.waitForFunction(()=>!window.qaAlarmState.alarms[0].enabled);
  stage='restart';await page.reload();await page.getByRole('tab',{name:'闹钟',exact:true}).click();
  check(!await page.getByRole('checkbox',{name:'启用 工作间隔提醒',exact:true}).isChecked(),'disabled preference survives reload');
  await page.getByRole('button',{name:'编辑 工作间隔提醒',exact:true}).click();
  await page.getByRole('combobox',{name:'重复方式',exact:true}).selectOption('daily');
  check(await page.getByRole('spinbutton',{name:'响铃间隔（分钟）',exact:true}).count()===0,'daily mode needs no interval');
  await page.getByRole('button',{name:'保存闹钟',exact:true}).click();await page.getByRole('button',{name:'编辑 工作间隔提醒',exact:true}).waitFor();
  await page.getByRole('button',{name:'删除 工作间隔提醒',exact:true}).click();await page.getByRole('button',{name:'确认删除',exact:true}).click();
  await page.waitForFunction(()=>window.qaAlarmState.alarms.length===0);
  await page.getByRole('button',{name:'添加闹钟',exact:true}).click();
  await page.evaluate(()=>window.qaCancelPicker=true);await page.getByRole('button',{name:'选择本地音乐',exact:true}).click();
  check(await page.getByText('尚未选择音乐',{exact:true}).count()===1,'cancelled picker leaves draft untouched');
  await page.getByRole('button',{name:'取消编辑',exact:true}).click();await page.getByRole('button',{name:'关闭设置',exact:true}).click();
  await page.getByRole('button',{name:'打开设置',exact:true}).waitFor();
  check(errors.length===0,errors.join('\n'));
  return 'PASS: settings tab, music picker/cancel, preview stop inside dialog, interval/duration validation, weekdays, overnight controls, save/restart, daily mode, current-ring stop, disable/delete';
 }catch(error){throw Error(stage+': '+error.message);}finally{await context.close();}
}
