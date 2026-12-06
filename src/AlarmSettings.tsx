import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useAlarms, type Alarm } from "./alarms";
const days = ["一", "二", "三", "四", "五", "六", "日"];
function newAlarm(): Alarm {
  return { id: crypto.randomUUID(), name: "音乐闹钟", enabled: true, musicPath: "", startTime: "09:00", endTime: "18:00", mode: "interval", durationSeconds: 30, intervalMinutes: 30, weekdays: [1,2,3,4,5,6,7] };
}
const musicName = (path: string) => path.split(/[\\/]/).pop() || "尚未选择音乐";
export default function AlarmSettings({ disabled, onPending }: { disabled: boolean; onPending: (pending: boolean) => void }) {
  const { snapshot, loading, pending, ready, error, action, refresh } = useAlarms();
  const [draft, setDraft] = useState<Alarm | null>(null), [baseRevision, setBaseRevision] = useState(0);
  const [choosing, setChoosing] = useState(false), [localError, setLocalError] = useState("");
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const locked = disabled || pending || choosing || loading;
  useEffect(() => { onPending(pending || choosing || draft !== null); }, [pending, choosing, draft !== null, onPending]);
  useEffect(() => () => onPending(false), [onPending]);
  const edit = (alarm: Alarm) => { setDraft(structuredClone(alarm)); setBaseRevision(snapshot.revision); setLocalError(""); setConfirmDelete(null); };
  const patch = (fields: Partial<Alarm>) => setDraft(current => current ? { ...current, ...fields } : current);
  const choose = async () => {
    setChoosing(true); setLocalError("");
    try {
      const music = await invoke<{ path: string; name: string } | null>("choose_alarm_music");
      if (music) patch({ musicPath: music.path });
    } catch (e) { setLocalError(String(e)); }
    finally { setChoosing(false); }
  };
  const save = async (event: React.FormEvent) => {
    event.preventDefault(); if (!draft) return; setLocalError("");
    if (!draft.musicPath || !draft.name.trim() || !draft.weekdays.length) { setLocalError("请填写名称、选择音乐，并至少选择一个星期。"); return; }
    if (draft.mode === "interval" && draft.durationSeconds > draft.intervalMinutes * 60) { setLocalError("持续时间不能超过响铃间隔。"); return; }
    const alarm = { ...draft, name: draft.name.trim() };
    const alarms = snapshot.alarms.some(item => item.id === alarm.id) ? snapshot.alarms.map(item => item.id === alarm.id ? alarm : item) : [...snapshot.alarms, alarm];
    if (await action("save_alarms", { alarms, expectedRevision: baseRevision })) { setDraft(null); setLocalError(""); }
  };
  if (!isTauri()) return <p className="muted">本地音乐闹钟请在 macOS 桌面版中使用。</p>;
  return <div className="alarm-settings">
    <h3>本地音乐闹钟</h3>
    <p className="muted">使用这台电脑的实际时间，与日期调试无关。设置保存在本机，不随打卡数据文件夹同步。</p>
    <p className="alarm-background-hint">有已启用的闹钟时，关闭窗口会隐藏到后台，点击 Dock 图标可重新打开。⌘Q 完全退出；应用退出、电脑休眠时不响铃，长时间休眠后不补响。</p>
    {(error || localError) && <p className="notice error" role="alert">{localError || error}</p>}
    {loading && <p role="status">正在读取闹钟…</p>}
    {!draft && <>
      <div className="alarm-list">
        {snapshot.alarms.map(alarm => {
          const next = snapshot.nextRings.find(item => item.id === alarm.id);
          return <article key={alarm.id} className="alarm-item">
            <div className="alarm-item-title"><strong>{alarm.name}</strong><label><input type="checkbox" aria-label={`启用 ${alarm.name}`} checked={alarm.enabled} disabled={locked}
              onChange={event => void action("save_alarms", { alarms: snapshot.alarms.map(item => item.id === alarm.id ? { ...item, enabled: event.target.checked } : item), expectedRevision: snapshot.revision })} />启用</label></div>
            <p>{alarm.startTime}{alarm.mode === "interval" ? `–${alarm.endTime} · 每 ${alarm.intervalMinutes} 分钟` : " · 每天一次"} · 每次 {alarm.durationSeconds} 秒</p>
            <p className="muted">周{alarm.weekdays.map(day => days[day-1]).join("、")} · {musicName(alarm.musicPath)}</p>
            {next && <small>下次：{new Date(next.at).toLocaleString("zh-CN", { hour12: false })}</small>}
            <div className="alarm-item-actions">
              <button className="secondary" disabled={locked} onClick={() => edit(alarm)}>编辑 {alarm.name}</button>
              <button className="secondary" disabled={locked || snapshot.ringing.some(item => !item.preview)} onClick={() => void action("preview_alarm", { musicPath: alarm.musicPath })}>试听 {alarm.name}</button>
              <button className="text-button" disabled={locked} onClick={() => setConfirmDelete(alarm.id)}>删除 {alarm.name}</button>
            </div>
            {confirmDelete === alarm.id && <div className="alarm-delete-confirm"><span>确定删除这个闹钟？</span><button className="secondary" disabled={locked} onClick={() => setConfirmDelete(null)}>取消删除</button>
              <button className="danger" disabled={locked} onClick={async () => { if (await action("save_alarms", { alarms: snapshot.alarms.filter(item => item.id !== alarm.id), expectedRevision: snapshot.revision })) setConfirmDelete(null); }}>确认删除</button></div>}
          </article>;
        })}
        {!loading && !snapshot.alarms.length && <p className="muted">还没有闹钟。选择一首本地音乐，设置第一次响铃时间。</p>}
      </div>
      <div className="alarm-item-actions"><button className="primary" disabled={locked || !ready} onClick={() => edit(newAlarm())}>添加闹钟</button><button className="secondary" disabled={locked} onClick={() => void refresh()}>刷新闹钟</button></div>
    </>}
    {draft && <form className="alarm-editor" onSubmit={save}>
      <label>闹钟名称<input aria-label="闹钟名称" required maxLength={100} value={draft.name} disabled={locked} onChange={event => patch({ name: event.target.value })} /></label>
      <div className="alarm-music-field"><span>本地音乐</span><span className="alarm-music-name" title={draft.musicPath}>{musicName(draft.musicPath)}</span><button type="button" className="secondary" disabled={locked} onClick={() => void choose()}>{choosing ? "正在选择…" : "选择本地音乐"}</button></div>
      <p className="muted">音乐使用系统音量；短于持续时长时会循环播放。保存的是文件路径，移动或删除音乐后请重新选择。</p>
      {draft.musicPath && <button type="button" className="secondary" disabled={locked || snapshot.ringing.some(item => !item.preview)} onClick={() => void action("preview_alarm", { musicPath: draft.musicPath })}>试听 10 秒</button>}
      <div className="alarm-field-row">
        <label>开始响铃<input aria-label="开始响铃" type="time" required value={draft.startTime} disabled={locked} onChange={event => patch({ startTime: event.target.value })} /></label>
        <label>重复方式<select aria-label="重复方式" value={draft.mode} disabled={locked} onChange={event => patch({ mode: event.target.value as Alarm["mode"] })}><option value="interval">按间隔重复</option><option value="daily">每天一次</option></select></label>
      </div>
      {draft.mode === "interval" && <div className="alarm-field-row">
        <label>结束时间<input aria-label="结束时间" type="time" required value={draft.endTime} disabled={locked} onChange={event => patch({ endTime: event.target.value })} /></label>
        <label>响铃间隔（分钟）<input aria-label="响铃间隔（分钟）" type="number" min={1} max={1440} required value={draft.intervalMinutes} disabled={locked} onChange={event => patch({ intervalMinutes: Number(event.target.value) })} /></label>
      </div>}
      {draft.mode === "interval" && <p className="muted">间隔从每次开始响铃起计算，结束时间不再响铃。结束不晚于开始时，表示跨到次日；相同时间表示 24 小时时段。跨天时按开始当天的星期判断。</p>}
      <label>每次持续时间（秒）<input aria-label="每次持续时间（秒）" type="number" min={1} max={3600} required value={draft.durationSeconds} disabled={locked} onChange={event => patch({ durationSeconds: Number(event.target.value) })} /></label>
      <fieldset className="alarm-weekdays"><legend>哪些天响铃</legend>{days.map((day, index) => <label key={day}><input type="checkbox" aria-label={`星期${day}`} checked={draft.weekdays.includes(index+1)} disabled={locked}
        onChange={event => patch({ weekdays: event.target.checked ? [...draft.weekdays,index+1].sort((a,b)=>a-b) : draft.weekdays.filter(value=>value!==index+1) })} />{day}</label>)}</fieldset>
      <div className="alarm-item-actions"><button type="submit" className="primary" disabled={locked}>保存闹钟</button><button type="button" className="secondary" disabled={locked} onClick={() => { setDraft(null); setLocalError(""); }}>取消编辑</button></div>
    </form>}
  </div>;
}
