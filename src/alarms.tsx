import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
export interface Alarm {
  id: string; name: string; enabled: boolean; musicPath: string;
  startTime: string; endTime: string; mode: "daily" | "interval";
  durationSeconds: number; intervalMinutes: number; weekdays: number[];
}
export interface AlarmSnapshot {
  revision: number; alarms: Alarm[];
  ringing: { id: string; name: string; preview: boolean; until: string }[];
  nextRings: { id: string; at: string }[]; error: string | null;
}
const empty: AlarmSnapshot = { revision: 0, alarms: [], ringing: [], nextRings: [], error: null };
function useAlarmService() {
  const [snapshot, setSnapshot] = useState<AlarmSnapshot>(empty);
  const [loading, setLoading] = useState(isTauri());
  const [error, setError] = useState("");
  const [readError, setReadError] = useState("");
  const [ready, setReady] = useState(false);
  const [inSettings, setInSettings] = useState(false);
  const [pending, setPending] = useState(false);
  const mutation = useRef(false), generation = useRef(0), live = useRef(true);
  const refresh = useCallback(async () => {
    if (!isTauri()) return;
    const request = ++generation.current;
    try {
      const next = await invoke<AlarmSnapshot>("load_alarms");
      if (live.current && request === generation.current && !mutation.current) { setSnapshot(next); setReady(true); setReadError(""); }
    } catch (e) { if (live.current && request === generation.current) setReadError(String(e)); }
    finally { if (live.current) setLoading(false); }
  }, []);
  useEffect(() => {
    live.current = true;
    void refresh();
    let disposed = false, stop: (() => void) | undefined;
    if (isTauri()) void listen("alarms-changed", () => { void refresh(); }).then(unlisten => { if (disposed) unlisten(); else stop = unlisten; }).catch(e => { if (!disposed) setError(String(e)); });
    window.addEventListener("focus", refresh);
    return () => { disposed = true; live.current = false; stop?.(); window.removeEventListener("focus", refresh); };
  }, [refresh]);
  useEffect(() => {
    if (!isTauri() || !snapshot.ringing.length) return;
    const timer = setInterval(() => { void refresh(); }, 1000);
    return () => clearInterval(timer);
  }, [snapshot.ringing.length, refresh]);
  const action = async (command: string, args: Record<string, unknown> = {}) => {
    if (mutation.current) return false;
    if (!isTauri()) { setError("本地音乐闹钟请在 macOS 桌面版中使用。"); return false; }
    mutation.current = true; ++generation.current; setPending(true); setError("");
    try {
      const next = await invoke<AlarmSnapshot>(command, args);
      if (live.current) { setSnapshot(next); setReady(true); }
      return true;
    } catch (e) { if (live.current) setError(String(e)); return false; }
    finally { mutation.current = false; if (live.current) { setPending(false); void refresh(); } }
  };
  return { snapshot, loading, pending, ready, error: error || readError, inSettings, setInSettings, refresh: async () => { setError(""); await refresh(); }, action, clearError: () => { setError(""); setReadError(""); } };
}
type Service = ReturnType<typeof useAlarmService>;
const AlarmContext = createContext<Service | null>(null);
export function AlarmProvider({ children }: { children: ReactNode }) {
  const service = useAlarmService(); return <AlarmContext.Provider value={service}>{children}</AlarmContext.Provider>;
}
export function useAlarms() {
  const value = useContext(AlarmContext); if (!value) throw Error("AlarmProvider missing"); return value;
}
export function AlarmStatus({ inline = false }: { inline?: boolean }) {
  const { snapshot, pending, action, ready, error, clearError, inSettings } = useAlarms();
  const fault = snapshot.error || (!ready ? error : "");
  if ((!inline && inSettings) || (!snapshot.ringing.length && !fault)) return null;
  return <aside className={`alarm-status${inline ? " alarm-status-inline" : ""}`} aria-label="闹钟播放状态" role="status">
    {snapshot.ringing.map(alarm => <div key={alarm.id}>
      <span><strong>{alarm.preview ? "正在试听" : "正在响铃"} · {alarm.name}</strong><small>将在 {new Date(alarm.until).toLocaleTimeString("zh-CN", { hour12: false })} 停止</small></span>
      <button className="primary" disabled={pending} onClick={() => void action("stop_alarms", { id: alarm.id })}>{alarm.preview ? "停止试听" : "停止本次响铃"}</button>
    </div>)}
    {fault && <div><span>{fault}</span><button className="secondary" disabled={pending} onClick={() => snapshot.error ? void action("clear_alarm_error") : clearError()}>知道了</button></div>}
    {snapshot.ringing.length > 1 && <button className="secondary" disabled={pending} onClick={() => void action("stop_alarms", { id: null })}>停止全部</button>}
  </aside>;
}
