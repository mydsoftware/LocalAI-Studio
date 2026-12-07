import React from 'react';
import { createRoot } from 'react-dom/client';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import './styles.css';
import { useStudio } from './store';
import { downloadActions, estimateDownloadEta, formatDownloadBytes } from './downloads';

type Descriptor = {
  id: string;
  name: string;
  author: string;
  task: string;
  downloads?: number;
  likes?: number;
  tags: string[];
  variants: { id: string; format: string; quantization?: string; file_size: number }[];
};

type Plan = {
  model: string;
  variant: string;
  runtime: string;
  backend: string;
  estimated_download_size: number;
  estimated_memory: number;
  compatibility_score: number;
  warnings: string[];
};

type RuntimeInfo = {
  id: string;
  installed: boolean;
  healthy: boolean;
  binary?: string;
  version?: string;
  capabilities: string[];
};

type Message = { role: 'user' | 'assistant'; content: string };

type DownloadJob = {
  id: string;
  url: string;
  destination: string;
  status: string;
  progress: number;
  downloaded_bytes: number;
  total_bytes?: number | null;
  expected_sha256?: string | null;
  speed_bytes_per_sec: number;
  error?: string | null;
};

type ModelAnalysis = {
  variants: { file_name: string; format: string; quantization?: string | null; file_size_bytes?: number | null }[];
  warnings: string[];
};

type Recommendation = {
  compatibility: string;
  hardware_fit: string;
  task_fit: string;
  runtime_support: string;
  backend: string;
  confidence: string;
  evidence: string[];
  unknowns: string[];
  warnings: string[];
};

const nav = [
  ['dashboard', 'داشبورد'],
  ['hardware', 'سخت‌افزار'],
  ['models', 'مدل‌ها'],
  ['downloads', 'دانلودها'],
  ['runtime', 'Runtime'],
  ['chat', 'گفتگو'],
  ['settings', 'تنظیمات'],
] as const;

function App() {
  const { page, setPage, hardware, scan, running } = useStudio();
  React.useEffect(() => void scan(), [scan]);
  const title = nav.find(([id]) => id === page)?.[1] ?? 'LocalAI Studio';
  return (
    <div className="app" dir="rtl">
      <aside>
        <div className="brand">◈ <span>LocalAI Studio</span></div>
        {nav.map(([id, label]) => (
          <button key={id} className={page === id ? 'nav active' : 'nav'} onClick={() => setPage(id)}>{label}</button>
        ))}
      </aside>
      <main>
        <header>
          <div><small>پلتفرم هوشمند اجرای مدل محلی</small><h1>{title}</h1></div>
          <button className="scan" onClick={() => void scan()}>↻ اسکن سخت‌افزار</button>
        </header>
        {page === 'dashboard' && <Dashboard />}
        {page === 'hardware' && <Hardware />}
        {page === 'models' && <Models />}
        {page === 'downloads' && <Downloads />}
        {page === 'runtime' && <Runtime />}
        {page === 'chat' && <Chat />}
        {page === 'settings' && <Settings />}
        {running && <div className="notice">مدل فعال: {running}</div>}
      </main>
    </div>
  );
}

function Dashboard() {
  const { hardware, running, setPage } = useStudio();
  return <>
    <section className="hero">
      <div>
        <span className="pill">Offline-first · Local Runtime</span>
        <h2>هوش مصنوعی محلی، متناسب با سیستم شما</h2>
        <p>سخت‌افزار واقعی سیستم شناسایی می‌شود، مدل‌ها از Hugging Face جستجو می‌شوند و اجرای GGUF از طریق llama.cpp انجام می‌شود.</p>
        <button onClick={() => setPage('models')}>کشف مدل‌ها ←</button>
      </div>
      <div className="orb">AI</div>
    </section>
    <section className="panel">
      <h2>وضعیت سیستم</h2>
      <div className="stats">
        <div>CPU<strong>{hardware.cpu}</strong></div>
        <div>RAM<strong>{hardware.ram}</strong></div>
        <div>GPU<strong>{hardware.gpu}</strong></div>
        <div>مدل فعال<strong>{running || 'هیچ مدل فعالی نیست'}</strong></div>
      </div>
    </section>
  </>;
}

function Hardware() {
  const { hardware, scan } = useStudio();
  return <section className="panel">
    <div className="panel-head"><h2>پروفایل سخت‌افزار</h2><button onClick={() => void scan()}>اسکن مجدد</button></div>
    <div className="stats">
      <div>سیستم‌عامل<strong>{hardware.os}</strong></div>
      <div>پردازنده<strong>{hardware.cpu}</strong></div>
      <div>RAM کل / آزاد<strong>{hardware.ram} / {hardware.availableRam}</strong></div>
      <div>Accelerator<strong>{hardware.backend}</strong></div>
    </div>
    <div className="panel"><b>GPU</b><p>{hardware.gpu}</p></div>
    <div className="notice">VRAM فقط وقتی نمایش داده می‌شود که از ابزار واقعی سیستم قابل خواندن باشد؛ مقدار ساختگی تولید نمی‌شود.</div>
  </section>;
}

function Models() {
  const { models, runPath } = useStudio();
  const [query, setQuery] = React.useState('qwen gguf');
  const [remote, setRemote] = React.useState<Descriptor[]>([]);
  const [loading, setLoading] = React.useState(false);
  const [error, setError] = React.useState('');
  const [plan, setPlan] = React.useState<Plan | null>(null);
  const [selectedModel, setSelectedModel] = React.useState('');
  const [analysis, setAnalysis] = React.useState<ModelAnalysis | null>(null);
  const [selectedVariant, setSelectedVariant] = React.useState('');
  const [requestedTask, setRequestedTask] = React.useState('text-generation');
  const [recommendation, setRecommendation] = React.useState<Recommendation | null>(null);
  const [localPath, setLocalPath] = React.useState('');

  async function search() {
    setLoading(true); setError('');
    try {
      const result = await invoke<Descriptor[]>('search_models', { query, limit: 12 });
      setRemote(result);
    } catch (e) {
      setRemote([]); setError(String(e));
    } finally { setLoading(false); }
  }

  async function inspect(id: string) {
    setError('');
    setRecommendation(null);
    setAnalysis(null);
    setSelectedModel(id);
    try {
      const result = await invoke<ModelAnalysis>('analyze_model', { modelId: id });
      const gguf = result.variants.filter(v => v.format === 'GGUF');
      setAnalysis(result);
      setSelectedVariant(gguf[0]?.file_name ?? '');
      if (!gguf.length) setError('برای این مدل فایل GGUF پیدا نشد؛ Runtime فعلی پروژه llama.cpp است.');
    } catch (e) { setError(String(e)); }
  }

  async function recommend() {
    if (!selectedModel || !selectedVariant) return;
    setError('');
    try {
      const result = await invoke<Recommendation>('recommend_huggingface_model', {
        modelId: selectedModel,
        variantFileName: selectedVariant,
        requestedTask: requestedTask.trim() || null,
      });
      setRecommendation(result);
    } catch (e) { setError(String(e)); }
  }

  async function inspectCatalog(id: string) {
    setError('');
    try {
      const result = await invoke<Plan>('smart_install_plan', { modelId: id, variantId: 'Q4_K_M' });
      setPlan(result);
    } catch (e) { setError(String(e)); }
  }

  async function runLocal() {
    setError('');
    try { await runPath(localPath.trim()); }
    catch (e) { setError(String(e)); }
  }

  return <section className="panel">
    <div className="panel-head"><div><h2>Model Explorer</h2><p>جستجو از Backend برنامه انجام می‌شود؛ Browser مستقیماً Token یا API خارجی را مدیریت نمی‌کند.</p></div></div>
    <div className="toolbar"><input className="search" value={query} onChange={e => setQuery(e.target.value)} onKeyDown={e => e.key === 'Enter' && void search()} placeholder="Qwen, Llama, coding, GGUF..."/><button onClick={() => void search()}>{loading ? 'در حال جستجو…' : 'جستجو'}</button></div>
    {error && <div className="notice warn">{error}</div>}
    {remote.map(m => <div className="model" key={m.id}><div><b>{m.id}</b><p>{m.task} · دانلود {formatNumber(m.downloads ?? 0)} · پسندیده {formatNumber(m.likes ?? 0)}</p></div><button onClick={() => void inspect(m.id)}>تحلیل و پیشنهاد</button><span className="tag">Hugging Face</span></div>)}

    {analysis && <div className="plan">
      <h3>تحلیل Variant واقعی از Hugging Face</h3>
      <p>{selectedModel}</p>
      <label>فایل GGUF
        <select className="search" value={selectedVariant} onChange={e => { setSelectedVariant(e.target.value); setRecommendation(null); }}>
          {analysis.variants.filter(v => v.format === 'GGUF').map(v => <option key={v.file_name} value={v.file_name}>{v.file_name}{v.quantization ? ` · ${v.quantization}` : ''}</option>)}
        </select>
      </label>
      <label>وظیفه موردنظر
        <input className="search" value={requestedTask} onChange={e => setRequestedTask(e.target.value)} placeholder="text-generation, coding, ..." />
      </label>
      <button disabled={!selectedVariant} onClick={() => void recommend()}>ارزیابی سازگاری</button>
      {analysis.warnings.map(w => <div className="notice warn" key={w}>{w}</div>)}
      {recommendation && <>
        <div className="stats">
          <div>سازگاری<strong>{recommendation.compatibility}</strong></div>
          <div>تناسب سخت‌افزار<strong>{recommendation.hardware_fit}</strong></div>
          <div>تناسب وظیفه<strong>{recommendation.task_fit}</strong></div>
          <div>Runtime<strong>{recommendation.runtime_support}</strong></div>
          <div>Backend<strong>{recommendation.backend}</strong></div>
          <div>اطمینان<strong>{recommendation.confidence}</strong></div>
        </div>
        <h4>شواهد</h4>{recommendation.evidence.map((item, i) => <div className="notice" key={i}>{item}</div>)}
        <h4>موارد نامشخص</h4>{recommendation.unknowns.map((item, i) => <div className="notice warn" key={i}>{item}</div>)}
        {recommendation.warnings.map((item, i) => <div className="notice warn" key={i}>{item}</div>)}
      </>}
    </div>}

    <h3>پیشنهادهای اولیه قابل تحلیل</h3>
    {models.map(m => <div className="model" key={m.id}><div><b>{m.name}</b><p>{m.task} · {m.quant} · {m.size}</p></div><button onClick={() => void inspectCatalog(m.id)}>Smart Plan</button></div>)}
    {plan && <div className="plan"><h3>برنامه نصب پیشنهادی</h3><p>{plan.model} / {plan.variant}</p><div className="stats"><div>امتیاز<strong>{plan.compatibility_score}%</strong></div><div>Runtime<strong>{plan.runtime}</strong></div><div>Backend<strong>{plan.backend}</strong></div><div>RAM تخمینی<strong>{bytes(plan.estimated_memory)}</strong></div></div>{plan.warnings.map(w => <div className="notice warn" key={w}>{w}</div>)}</div>}

    <div className="panel">
      <h3>اجرای مدل GGUF محلی</h3>
      <p>مسیر کامل فایل GGUF را وارد کنید. برنامه فقط فایل واقعی را می‌پذیرد و llama-server را روی localhost اجرا می‌کند.</p>
      <div className="toolbar"><input className="search" value={localPath} onChange={e => setLocalPath(e.target.value)} placeholder="C:\\Models\\model.gguf یا /home/user/models/model.gguf"/><button disabled={!localPath.trim()} onClick={() => void runLocal()}>اجرا</button></div>
    </div>
  </section>;
}


function Downloads() {
  const [jobs, setJobs] = React.useState<DownloadJob[]>([]);
  const [url, setUrl] = React.useState('');
  const [destination, setDestination] = React.useState('');
  const [checksum, setChecksum] = React.useState('');
  const [busy, setBusy] = React.useState(false);
  const [error, setError] = React.useState('');

  const refresh = React.useCallback(async () => {
    try { setJobs(await invoke<DownloadJob[]>('list_downloads')); }
    catch (e) { setError(String(e)); }
  }, []);

  React.useEffect(() => {
    void refresh();
    let unlisten: (() => void) | undefined;
    void listen<DownloadJob>('download://progress', event => {
      const job = event.payload;
      setJobs(current => [job, ...current.filter(item => item.id !== job.id)]);
    }).then(fn => { unlisten = fn; });
    return () => { unlisten?.(); };
  }, [refresh]);

  async function start(e: React.FormEvent) {
    e.preventDefault();
    if (!url.trim() || !destination.trim() || busy) return;
    setBusy(true); setError('');
    try {
      await invoke<string>('start_download', {
        url: url.trim(),
        destination: destination.trim(),
        expectedSha256: checksum.trim() || null,
      });
      setUrl(''); setChecksum('');
      await refresh();
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }

  async function control(command: 'pause_download' | 'resume_download' | 'cancel_download', id: string) {
    setError('');
    try { await invoke(command, { id }); await refresh(); }
    catch (e) { setError(String(e)); }
  }

  return <section className="panel">
    <div className="panel-head"><div><h2>مدیریت دانلودها</h2><p>دانلود پس‌زمینه، ادامه خودکار فایل نیمه‌کاره و حداکثر دو دانلود هم‌زمان</p></div><button onClick={() => void refresh()}>به‌روزرسانی</button></div>
    <form className="download-form" onSubmit={start}>
      <label>آدرس مستقیم فایل<input className="search" value={url} onChange={e => setUrl(e.target.value)} placeholder="https://.../model.gguf" /></label>
      <label>مسیر ذخیره فایل در سیستم<input className="search" value={destination} onChange={e => setDestination(e.target.value)} placeholder="مسیر کامل فایل مقصد" /></label>
      <label>SHA-256 (اختیاری)<input className="search" value={checksum} onChange={e => setChecksum(e.target.value)} placeholder="۶۴ رقم هگزادسیمال" /></label>
      <button disabled={busy || !url.trim() || !destination.trim()}>{busy ? 'در حال ثبت…' : 'شروع دانلود'}</button>
    </form>
    {error && <div className="notice warn">{error}</div>}
    {!jobs.length && <div className="notice">هنوز دانلودی ثبت نشده است.</div>}
    {jobs.map(job => {
      const eta = estimateDownloadEta(job.total_bytes, job.downloaded_bytes, job.speed_bytes_per_sec);
      const actions = downloadActions(job.status);
      return <article className="download-job" key={job.id}>
        <div className="panel-head"><b>{job.destination.split(/[\\/]/).pop() || job.destination}</b><span className={job.status === 'COMPLETED' ? 'good' : job.status === 'FAILED' || job.status === 'INTERRUPTED' ? 'warn' : 'tag'}>{job.status}</span></div>
        <div className="progress-track"><div className="progress-fill" style={{ width: `${Math.max(0, Math.min(100, job.progress))}%` }} /></div>
        <div className="download-meta">
          <span>{job.progress.toFixed(1)}٪</span>
          <span>{formatDownloadBytes(job.downloaded_bytes)}{job.total_bytes ? ` / ${formatDownloadBytes(job.total_bytes)}` : ''}</span>
          <span>{job.speed_bytes_per_sec ? `${formatDownloadBytes(job.speed_bytes_per_sec)}/s` : '—'}</span>
          <span>{eta === null ? 'زمان نامشخص' : `باقی‌مانده: ${Math.floor(eta / 60)}:${String(eta % 60).padStart(2, '0')}`}</span>
        </div>
        {job.error && <div className="notice warn">{job.error}</div>}
        <div className="download-actions">
          {actions.canPause && <button onClick={() => void control('pause_download', job.id)}>مکث</button>}
          {actions.canResume && <button onClick={() => void control('resume_download', job.id)}>ادامه</button>}
          {actions.canCancel && <button className="danger" onClick={() => void control('cancel_download', job.id)}>لغو</button>}
          {actions.canRetry && <button onClick={() => void invoke<string>('start_download', { url: job.url, destination: job.destination, expectedSha256: job.expected_sha256 }).then(refresh).catch(e => setError(String(e)))}>تلاش دوباره / ادامه فایل</button>}
        </div>
      </article>;
    })}
  </section>;
}

function Runtime() {
  const { running, stop } = useStudio();
  const [items, setItems] = React.useState<RuntimeInfo[]>([]);
  const [error, setError] = React.useState('');
  const refresh = React.useCallback(async () => {
    try { setItems(await invoke<RuntimeInfo[]>('runtime_status')); setError(''); }
    catch (e) { setError(String(e)); }
  }, []);
  React.useEffect(() => void refresh(), [refresh]);
  return <section className="panel">
    <div className="panel-head"><h2>Runtime Manager</h2><button onClick={() => void refresh()}>بررسی مجدد</button></div>
    {error && <div className="notice warn">{error}</div>}
    {items.map(r => <div className="runtime" key={r.id}><div><b>{r.id}</b><p>{r.installed ? 'نصب شده' : 'نصب نشده'} · {r.version ?? 'نسخه نامشخص'}<br/>{r.binary ?? 'Binary در PATH پیدا نشد'}</p></div><span className={r.healthy ? 'good' : 'warn'}>{r.healthy ? 'سالم' : 'نیازمند نصب'}</span></div>)}
    {running && <button onClick={() => void stop()}>توقف مدل فعال</button>}
  </section>;
}

function Chat() {
  const { running } = useStudio();
  const [text, setText] = React.useState('');
  const [messages, setMessages] = React.useState<Message[]>([]);
  const [busy, setBusy] = React.useState(false);
  const [error, setError] = React.useState('');

  async function send(e: React.FormEvent) {
    e.preventDefault();
    const content = text.trim();
    if (!content || busy) return;
    const next = [...messages, { role: 'user' as const, content }];
    setMessages(next); setText(''); setBusy(true); setError('');
    try {
      const reply = await invoke<string>('chat_completion', { messages: next });
      setMessages([...next, { role: 'assistant', content: reply }]);
    } catch (err) { setError(String(err)); }
    finally { setBusy(false); }
  }

  return <section className="panel chat">
    <div className="panel-head"><div><h2>گفتگوی محلی</h2><p>{running ? `Runtime فعال برای ${running}` : 'ابتدا یک فایل GGUF را اجرا کنید.'}</p></div></div>
    <div className="messages">{messages.map((m, i) => <div className={m.role === 'user' ? 'user' : 'ai'} key={`${m.role}-${i}`}>{m.content}</div>)}</div>
    {error && <div className="notice warn">{error}</div>}
    <form onSubmit={send}><input value={text} onChange={e => setText(e.target.value)} disabled={!running || busy} placeholder={running ? 'پیام خود را بنویسید…' : 'مدلی اجرا نشده است'}/><button disabled={!running || busy}>{busy ? 'در حال تولید…' : 'ارسال'}</button></form>
  </section>;
}

function Settings() {
  return <section className="panel"><h2>تنظیمات v1.0</h2><div className="settings"><label>API محلی<input value="127.0.0.1:1234" readOnly/></label><label>Runtime اصلی<input value="llama.cpp" readOnly/></label><label>فرمت اجرای مستقیم<input value="GGUF" readOnly/></label></div><div className="notice">سرور Runtime فقط روی localhost راه‌اندازی می‌شود.</div></section>;
}

function formatNumber(n: number) { return new Intl.NumberFormat('fa-IR', { notation: 'compact' }).format(n); }
function bytes(n: number) { return `${(n / 1024 / 1024 / 1024).toFixed(1)} GB`; }

createRoot(document.getElementById('root')!).render(<App />);
