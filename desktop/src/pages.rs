/// Inline HTML pages rendered in WKWebView before a workspace backend is active
/// (launcher, loading state, and fatal startup error).

const BASE_CSS: &str = r#"
:root { color-scheme: dark; }
* { box-sizing: border-box; }
html, body { height: 100%; margin: 0; background: #11161f; color: #ece7de; font: 14px/1.6 -apple-system, BlinkMacSystemFont, "Hiragino Sans", system-ui, sans-serif; -webkit-font-smoothing: antialiased; user-select: none; -webkit-user-select: none; }
.drag { position: fixed; top: 0; left: 0; right: 0; height: 46px; }
.wrap { height: 100%; display: flex; flex-direction: column; align-items: center; justify-content: center; padding: 32px 24px; }
.card { width: 100%; max-width: 520px; background: #151b28; border: 1px solid #252f43; border-radius: 14px; padding: 28px; box-shadow: 0 24px 64px rgba(0,0,0,0.45); }
.head { display: flex; align-items: center; gap: 14px; margin-bottom: 14px; }
.head h1 { margin: 0; font-size: 20px; font-weight: 600; letter-spacing: 0.03em; }
.head p { margin: 2px 0 0; font-size: 12px; color: #8d96aa; }
.desc { margin: 0 0 20px; color: #c9c4bb; font-size: 13px; }
.actions { display: flex; flex-direction: column; gap: 10px; }
.btn { display: flex; align-items: center; justify-content: space-between; width: 100%; padding: 11px 14px; border-radius: 8px; border: 1px solid #2f3a52; background: #1b2232; color: #ece7de; font: inherit; font-size: 13px; font-weight: 500; cursor: pointer; text-align: left; }
.btn:hover { background: #222b3e; border-color: #3d4b69; }
.btn.primary { background: #f2a0a6; border-color: #f2a0a6; color: #3a1418; font-weight: 600; }
.btn.primary:hover { background: #f6b4b9; }
.btn small { font-size: 11px; opacity: 0.72; font-weight: 400; }
.recent { margin-top: 20px; padding-top: 16px; border-top: 1px solid #252f43; }
.recent h2 { margin: 0 0 8px; font-size: 11px; text-transform: uppercase; letter-spacing: 0.08em; color: #8d96aa; font-weight: 600; }
.recent-item { display: flex; flex-direction: column; width: 100%; padding: 8px 10px; border-radius: 6px; border: 0; background: transparent; color: #ece7de; cursor: pointer; text-align: left; font: inherit; }
.recent-item:hover { background: #1b2232; }
.recent-item .path { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 11px; color: #8d96aa; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.spinner { width: 22px; height: 22px; border: 2px solid #2c374d; border-top-color: #f2a0a6; border-radius: 50%; animation: spin 0.8s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
.err-box { margin: 14px 0 18px; padding: 12px; border-radius: 8px; background: rgba(224, 97, 108, 0.12); border: 1px solid rgba(224, 97, 108, 0.35); color: #ffd4d8; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; white-space: pre-wrap; word-break: break-word; user-select: text; -webkit-user-select: text; }
"#;

const LOGO_SVG: &str = r##"<svg width="44" height="44" viewBox="0 0 128 128" fill="none" aria-hidden="true">
<defs>
<linearGradient id="bg" x1="14" y1="4" x2="114" y2="124" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#24304B"/><stop offset="48%" stop-color="#151C2D"/><stop offset="100%" stop-color="#0B0F19"/></linearGradient>
<linearGradient id="shari" x1="56" y1="64" x2="68" y2="96" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FAF6EF"/><stop offset="100%" stop-color="#C2B8A8"/></linearGradient>
<linearGradient id="base" x1="20" y1="30" x2="108" y2="82" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFD6DA"/><stop offset="32%" stop-color="#F7A2AA"/><stop offset="72%" stop-color="#E47784"/><stop offset="100%" stop-color="#C45160"/></linearGradient>
<linearGradient id="sashi" x1="64" y1="32" x2="64" y2="82" gradientUnits="userSpaceOnUse"><stop offset="0%" stop-color="#FFF9FA" stop-opacity="0.96"/><stop offset="100%" stop-color="#F7CBD0" stop-opacity="0.8"/></linearGradient>
<clipPath id="sc"><path d="M33 72 C33 67, 42 65, 65 65 C88 65, 96 67, 96 72 L94 84 C92.5 91, 82 94.5, 65 94.5 C48 94.5, 37 91, 35 84 Z"/></clipPath>
<clipPath id="nc"><path d="M16 74 C15 62, 22 49, 36 42 C52 34, 72 32, 91 38 C105 42, 114 53, 114 66 C114 74, 108 80, 99 80 C90 80, 82 77, 74 76 C60 74, 48 75, 36 79 C26 82, 17 81, 16 74 Z"/></clipPath>
</defs>
<rect x="2" y="2" width="124" height="124" rx="28" fill="url(#bg)"/>
<g transform="rotate(-9 64 64) translate(0 4)">
<ellipse cx="64" cy="95.5" rx="43" ry="6.8" fill="#04070E" opacity="0.78"/>
<g clip-path="url(#sc)"><path d="M33 72 C33 67, 42 65, 65 65 C88 65, 96 67, 96 72 L94 84 C92.5 91, 82 94.5, 65 94.5 C48 94.5, 37 91, 35 84 Z" fill="url(#shari)"/></g>
<g clip-path="url(#nc)">
<path d="M16 74 C15 62, 22 49, 36 42 C52 34, 72 32, 91 38 C105 42, 114 53, 114 66 C114 74, 108 80, 99 80 C90 80, 82 77, 74 76 C60 74, 48 75, 36 79 C26 82, 17 81, 16 74 Z" fill="url(#base)"/>
<path d="M24.5 83 C28.5 66, 35 52, 45.5 37 L50.2 36.5 C40.2 51.5, 34.5 65.5, 30.8 83 Z" fill="url(#sashi)"/>
<path d="M43.5 81 C48.5 63, 56 48, 67.5 33 L72.8 33.5 C61.8 48.5, 55 63.5, 50.2 81 Z" fill="url(#sashi)"/>
<path d="M63.5 79.5 C69 63, 77 49, 87.5 35.5 L92.5 37.5 C82.5 50.5, 75.5 64, 70 80 Z" fill="url(#sashi)"/>
<path d="M84 82 C89.5 68, 96.5 56, 104.5 45 L108.8 48.5 C101 59, 95 70.5, 90 82.5 Z" fill="url(#sashi)" opacity="0.88"/>
</g>
</g>
</svg>"##;

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn loading_html(message: &str) -> String {
    format!(
        r#"<!doctype html><meta charset="utf-8"><title>大トロ — Otoro</title><style>{BASE_CSS}</style>
<div class="drag" onmousedown="window.__OTORO_DESKTOP__?.startDrag()"></div>
<div class="wrap">
  <div class="card" style="max-width:400px;text-align:center">
    <div style="display:flex;justify-content:center;margin-bottom:14px">{LOGO_SVG}</div>
    <div style="display:flex;align-items:center;justify-content:center;gap:10px">
      <div class="spinner"></div>
      <span>{}</span>
    </div>
  </div>
</div>"#,
        escape_html(message)
    )
}

pub fn launcher_html(recent: &[String]) -> String {
    let recent_section = if recent.is_empty() {
        String::new()
    } else {
        let mut items = String::new();
        for p in recent {
            let name = std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone());
            let json_path = serde_json::to_string(p).unwrap_or_else(|_| "\"\"".into());
            items.push_str(&format!(
                r#"<button class="recent-item" onclick='window.__OTORO_DESKTOP__.openWorkspace("open", {json_path})'>
                  <span>{}</span><span class="path">{}</span>
                </button>"#,
                escape_html(&name),
                escape_html(p)
            ));
        }
        format!(r#"<div class="recent"><h2>最近のワークスペース / Recent</h2>{items}</div>"#)
    };

    format!(
        r#"<!doctype html><meta charset="utf-8"><title>大トロ — Otoro</title><style>{BASE_CSS}</style>
<div class="drag" onmousedown="window.__OTORO_DESKTOP__?.startDrag()"></div>
<div class="wrap">
  <div class="card">
    <div class="head">
      {LOGO_SVG}
      <div>
        <h1>大トロ Otoro</h1>
        <p>Local-first domain ontology IDE</p>
      </div>
    </div>
    <p class="desc">ワークスペースを開くか、5 つのサービスが入ったデモから始めてください。<br/>Open a workspace or launch the 5-service commerce demo.</p>
    <div class="actions">
      <button class="btn primary" onclick='window.__OTORO_DESKTOP__.openWorkspace("demo")'>
        <span>デモワークスペースを開く / Open Demo</span>
        <small>5 services</small>
      </button>
      <button class="btn" onclick='window.__OTORO_DESKTOP__.openWorkspace("open")'>
        <span>ワークスペースを開く… / Open Workspace…</span>
        <small>⌘O</small>
      </button>
      <button class="btn" onclick='window.__OTORO_DESKTOP__.openWorkspace("create")'>
        <span>新しいワークスペースを作成… / New Workspace…</span>
        <small>⇧⌘N</small>
      </button>
    </div>
    {recent_section}
  </div>
</div>"#
    )
}

pub fn error_html(title: &str, details: &str) -> String {
    format!(
        r#"<!doctype html><meta charset="utf-8"><title>大トロ — Otoro</title><style>{BASE_CSS}</style>
<div class="drag" onmousedown="window.__OTORO_DESKTOP__?.startDrag()"></div>
<div class="wrap">
  <div class="card">
    <div class="head">
      {LOGO_SVG}
      <div>
        <h1>{}</h1>
        <p>大トロ Desktop</p>
      </div>
    </div>
    <div class="err-box">{}</div>
    <div class="actions">
      <button class="btn primary" onclick='window.__OTORO_DESKTOP__.openWorkspace("demo")'>
        <span>デモワークスペースで再試行 / Retry with Demo</span>
      </button>
      <button class="btn" onclick='window.__OTORO_DESKTOP__.openWorkspace("open")'>
        <span>別のワークスペースを選択… / Choose Workspace…</span>
      </button>
    </div>
  </div>
</div>"#,
        escape_html(title),
        escape_html(details)
    )
}
