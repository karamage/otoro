//! otoro CLI. Every command works on a workspace directory (default: ./.otoro, or
//! $OTORO_WORKSPACE), and nothing ever leaves the machine. With no command it serves the IDE;
//! launched from Otoro.app it opens the native window.

#[cfg(feature = "desktop")]
mod desktop;
mod format;

use clap::{Args, Parser, Subcommand};
use format::*;
use otoro_core::exporter::export_ontology;
use otoro_core::impact::analyze_impact;
use otoro_core::proposals::Locale;
use otoro_core::search::{SearchIndex, SearchOptions};
use otoro_core::util::{OtoroError, Result};
use otoro_core::views::{concept_detail, review_queue};
use otoro_core::workspace::{AddRepoOptions, AnalysisProgress, AnalysisResult, RepoPatch, ServiceInput, ServicePatch, Workspace, DB_FILE};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "otoro", version, about = "大トロ — an IDE for the domain knowledge hidden in your repositories")]
struct Cli {
    /// workspace directory (default: ./.otoro or $OTORO_WORKSPACE)
    #[arg(short, long, global = true, value_name = "DIR")]
    workspace: Option<String>,
    #[command(flatten)]
    serve: ServeArgs,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Args, Clone)]
struct ServeArgs {
    /// port
    #[arg(short, long, default_value_t = 4649)]
    port: u16,
    /// interface to bind
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// do not open a browser
    #[arg(long)]
    no_open: bool,
    /// create the workspace if it does not exist yet
    #[arg(long)]
    create: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// create a workspace
    Init {
        /// workspace display name
        #[arg(long)]
        name: Option<String>,
    },
    /// register local Git repositories (read-only: Otoro never writes to them)
    Add {
        /// paths to Git working trees
        #[arg(required = true)]
        paths: Vec<String>,
        /// display name (single repository only)
        #[arg(long)]
        name: Option<String>,
        /// branch or commit to analyze (default: current branch)
        #[arg(long = "ref")]
        ref_: Option<String>,
        /// HTTP hosts served by this repository, e.g. https://orders.example.test
        #[arg(long = "host", num_args = 1..)]
        hosts: Option<Vec<String>>,
        /// event bus ID shared with other repositories, e.g. commerce
        #[arg(long)]
        bus: Option<String>,
        /// only analyze these directories
        #[arg(long, num_args = 1..)]
        include: Option<Vec<String>>,
        /// exclude paths matching these globs
        #[arg(long, num_args = 1..)]
        exclude: Option<Vec<String>>,
    },
    /// list registered repositories
    #[command(visible_alias = "ls")]
    Repos {
        /// check for new commits first
        #[arg(long)]
        check: bool,
    },
    /// configure a repository's default service (hosts, bus, name, ref)
    Set {
        /// repository name or id
        repo: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long = "ref")]
        ref_: Option<String>,
        /// replace HTTP hosts
        #[arg(long = "host", num_args = 1..)]
        hosts: Option<Vec<String>>,
        /// event bus ID ('' to clear)
        #[arg(long)]
        bus: Option<String>,
        #[arg(long, num_args = 1..)]
        include: Option<Vec<String>>,
        #[arg(long, num_args = 1..)]
        exclude: Option<Vec<String>>,
    },
    /// manage services inside a repository (monorepos)
    Service {
        #[command(subcommand)]
        cmd: ServiceCmd,
    },
    /// unregister a repository (decisions and evidence stay as history)
    Remove {
        repo: String,
        /// do not ask
        #[arg(short, long)]
        yes: bool,
    },
    /// reconnect a moved repository, keeping its ID and history
    Relocate { repo: String, path: String },
    /// analyze repositories at their pinned commit (incremental by default)
    #[command(visible_alias = "scan")]
    Analyze {
        /// repository names or ids (default: all)
        repos: Vec<String>,
        /// ignore the per-file cache
        #[arg(long)]
        full: bool,
    },
    /// search terms, aliases, symbols, paths, HTTP paths and topics
    Search {
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// show a concept: definition, aliases, rules, implementations and evidence
    Show {
        term: String,
        #[arg(long)]
        json: bool,
    },
    /// trace what a business concept reaches: callers, subscribers and dependents
    Impact {
        /// concept name, alias or id
        term: String,
        /// max hops through calls / HTTP / events / dependencies
        #[arg(short, long, default_value_t = 3)]
        depth: i64,
        /// also follow unreviewed candidates (marked as inferred)
        #[arg(long)]
        candidates: bool,
        #[arg(long)]
        json: bool,
    },
    /// list what needs a human decision
    Review,
    /// export the ontology as schema-versioned JSON (no source text, no absolute paths)
    Export {
        /// write to a file instead of stdout
        #[arg(short, long)]
        output: Option<String>,
        /// include unreviewed candidates
        #[arg(long)]
        candidates: bool,
    },
    /// write a consistent copy of the workspace database
    Backup { file: String },
    /// restore a workspace from a backup file
    Restore {
        file: String,
        /// overwrite an existing workspace
        #[arg(short, long)]
        force: bool,
    },
    /// open the IDE in your browser (default command)
    Serve(ServeArgs),
    /// create a five-service commerce sample and open the IDE
    Demo {
        /// where to create the demo (default: ~/.otoro/demo)
        #[arg(long)]
        dir: Option<String>,
        /// recreate the demo from scratch
        #[arg(long)]
        reset: bool,
        #[arg(short, long, default_value_t = 4649)]
        port: u16,
        /// do not open a browser
        #[arg(long)]
        no_open: bool,
        /// only create the demo workspace
        #[arg(long)]
        no_serve: bool,
        /// language of generated drafts: ja or en
        #[arg(long, default_value = "ja")]
        lang: String,
    },
    /// run an MCP server on stdio so coding agents can query the ontology
    Mcp,
    /// open the native desktop window
    #[cfg(feature = "desktop")]
    Desktop {
        /// open the demo workspace
        #[arg(long)]
        demo: bool,
        /// load the web UI from a dev server (e.g. http://localhost:5173)
        #[arg(long)]
        dev_url: Option<String>,
    },
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// add a service to a repository
    Add {
        repo: String,
        #[arg(long)]
        name: String,
        /// directory of this service inside the repository
        #[arg(long, default_value = "")]
        root: String,
        #[arg(long = "host", num_args = 1..)]
        hosts: Option<Vec<String>>,
        #[arg(long)]
        bus: Option<String>,
    },
}

fn absolute(p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn workspace_dir(flag: &Option<String>) -> String {
    let raw = flag.clone().or_else(|| std::env::var("OTORO_WORKSPACE").ok()).unwrap_or_else(|| ".otoro".into());
    let abs = absolute(&raw);
    // Normalize "." and ".." without touching the filesystem.
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

fn short(s: &str, n: usize) -> &str {
    &s[..s.len().min(n)]
}

fn print_progress(p: &AnalysisProgress) {
    let mut err = std::io::stderr();
    if !err.is_terminal() {
        return;
    }
    let bar = if p.total > 0 { format!(" {}/{}", p.done, p.total) } else { String::new() };
    let _ = write!(err, "\r\x1b[2K{} {} {}", dim("⟳"), p.repo_name, dim(&format!("{}{bar}", p.phase)));
    if matches!(p.phase.as_str(), "done" | "failed" | "cancelled") {
        let _ = write!(err, "\r\x1b[2K");
    }
    let _ = err.flush();
}

fn print_results(results: &[AnalysisResult]) {
    for r in results {
        match (&r.stats, &r.reconcile, r.ok) {
            (Some(s), Some(rec), true) => {
                println!(
                    "{} {} {}  {} files ({} {} {}, {} cached, {} excluded)  {} symbols · {} contracts · {} rules  {}",
                    green("✓"),
                    bold(&r.repo_name),
                    dim(short(r.commit.as_deref().unwrap_or(""), 10)),
                    s.files,
                    green(&format!("+{}", s.added)),
                    yellow(&format!("~{}", s.changed)),
                    red(&format!("-{}", s.deleted)),
                    s.reused,
                    s.excluded,
                    s.symbols,
                    s.endpoints,
                    s.guards,
                    dim(&format!("{}ms", r.duration_ms))
                );
                let mut notes = Vec::new();
                if rec.concepts_added > 0 {
                    notes.push(format!("{} new candidates", rec.concepts_added));
                }
                if rec.connections_added > 0 {
                    notes.push(format!("{} new connections", rec.connections_added));
                }
                if rec.connections_stale > 0 {
                    notes.push(yellow(&format!("{} connections need review", rec.connections_stale)));
                }
                if rec.evidence_stale > 0 {
                    notes.push(yellow(&format!("{} evidence stale", rec.evidence_stale)));
                }
                if rec.reproposed > 0 {
                    notes.push(yellow(&format!("{} re-proposed", rec.reproposed)));
                }
                if !notes.is_empty() {
                    println!("  {} {}", dim("→"), notes.join(", "));
                }
            }
            _ => {
                let mark = if r.status == "cancelled" { yellow("■") } else { red("✗") };
                println!("{mark} {} {}", bold(&r.repo_name), r.status);
                for e in r.errors.iter().take(10) {
                    let at = if e.path.is_empty() { String::new() } else { format!("{}{}", e.path, e.line.map(|l| format!(":{l}")).unwrap_or_default()) };
                    println!("  {} {}", red(&at), e.message);
                }
                if r.status == "failed" {
                    println!("{}", dim("  The previously published result is kept."));
                }
            }
        }
    }
}

fn open_browser(url: &str) {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(windows) {
        ("cmd", vec!["/c", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime")
}

fn serve(ws: Workspace, port: u16, host: &str, open: bool) -> Result<()> {
    let dir = ws.dir.clone();
    let rt = runtime();
    rt.block_on(async move {
        let server = otoro_server::start(
            ws,
            otoro_server::ServeOptions { port, host: host.to_string(), web_root: std::env::var_os("OTORO_WEB_ROOT").map(PathBuf::from), quiet: false },
        )
        .await
        .map_err(|e| OtoroError::new("listen-failed", format!("Could not listen on {host}:{port}: {e}")))?;
        println!("\n  {} {}\n", otoro("大トロ"), dim(&format!("Otoro {VERSION}")));
        println!("  {}        {}", bold("IDE"), cyan(&server.url));
        println!("  {}  {}", bold("Workspace"), dir);
        println!("{}", dim(&format!("\n  Local only: bound to {host}. Press Ctrl+C to stop.\n")));
        if open {
            open_browser(&server.url);
        }
        let _ = tokio::signal::ctrl_c().await;
        server.close().await;
        Ok(())
    })
}

fn analyze_with_ctrl_c(ws: &Workspace, repos: &[String], full: bool) -> Result<Vec<AnalysisResult>> {
    // A second connection lets Ctrl+C cancel the analysis running on this one.
    let canceller = ws.connect_again()?;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    let watcher = rt.spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("{}", yellow("\nCancelling… the previous result stays published."));
            canceller.cancel_analysis();
        }
    });
    let handle = std::thread::spawn(move || rt.block_on(async { std::future::pending::<()>().await }));
    let results = ws.analyze(repos, full, &mut print_progress);
    watcher.abort();
    drop(handle);
    results
}

fn run(cli: Cli) -> Result<i32> {
    let wsdir = workspace_dir(&cli.workspace);
    let open_ws = |create: bool| Workspace::open(&wsdir, create);
    let Some(command) = cli.command else {
        return serve_cmd(&wsdir, &cli.serve);
    };
    match command {
        Cmd::Init { name } => {
            let existed = Path::new(&wsdir).join(DB_FILE).exists();
            let ws = open_ws(true)?;
            if let Some(n) = name {
                ws.set_name(&n)?;
            }
            if existed {
                println!("Workspace already exists: {wsdir}");
            } else {
                println!("{} Created workspace {wsdir}", green("✓"));
            }
            println!("{}", dim("Next: otoro add <path-to-git-repo> && otoro analyze && otoro"));
        }
        Cmd::Add { paths, name, ref_, hosts, bus, include, exclude } => {
            let ws = open_ws(true)?;
            let single = paths.len() == 1;
            for p in paths.iter() {
                let r = ws.add_repo(&AddRepoOptions {
                    path: p.clone(),
                    name: if single { name.clone() } else { None },
                    ref_: ref_.clone(),
                    include: include.clone(),
                    exclude: exclude.clone(),
                    hosts: hosts.clone(),
                    bus: bus.clone(),
                })?;
                if r.existing {
                    println!("{} {} is already registered ({})", yellow("•"), r.repo.name, short(&r.repo.id, 8));
                } else {
                    println!(
                        "{} Registered {} {}",
                        green("✓"),
                        bold(&r.repo.name),
                        dim(&format!("{} · {}", r.repo.ref_.clone().unwrap_or_default(), short(&r.repo.id, 8)))
                    );
                }
                if let Some(c) = r.reconnect_candidate {
                    println!(
                        "{}",
                        yellow(&format!("  This looks like \"{}\", whose path is gone. To keep its history: otoro relocate {} {p}", c.name, short(&c.id, 8)))
                    );
                }
            }
        }
        Cmd::Repos { check } => {
            let ws = open_ws(false)?;
            if check {
                ws.check_updates()?;
            }
            let mut rows = Vec::new();
            for r in ws.list_repos()? {
                let svcs = ws.list_services(Some(&r.id))?;
                let hb = svcs
                    .iter()
                    .map(|s| {
                        let mut parts = Vec::new();
                        if !s.hosts.is_empty() {
                            parts.push(s.hosts.join(" "));
                        }
                        if let Some(b) = s.bus.as_deref().filter(|b| !b.is_empty()) {
                            parts.push(format!("bus:{b}"));
                        }
                        parts.join(" ")
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                rows.push(vec![
                    bold(&r.name),
                    status_badge(&r.status),
                    r.ref_.clone().unwrap_or_default(),
                    r.published_commit.as_deref().map(|c| short(c, 10).to_string()).unwrap_or_else(|| dim("—")),
                    hb,
                    dim(short(&r.id, 8)),
                ]);
            }
            if rows.is_empty() {
                println!("{}", dim("No repositories. Use: otoro add <path>"));
            } else {
                println!("{}", table(&["name", "status", "ref", "commit", "hosts / bus", "id"], &rows));
            }
        }
        Cmd::Set { repo, name, ref_, hosts, bus, include, exclude } => {
            let ws = open_ws(false)?;
            let r = ws.find_repo(&repo)?;
            if name.is_some() || ref_.is_some() || include.is_some() || exclude.is_some() {
                ws.update_repo(&r.id, &RepoPatch { name: name.clone(), ref_, include, exclude })?;
            }
            let svc =
                ws.list_services(Some(&r.id))?.into_iter().find(|s| s.is_default).ok_or_else(|| OtoroError::new("service-not-found", "No default service"))?;
            if hosts.is_some() || bus.is_some() || name.is_some() {
                ws.update_service(&svc.id, &ServicePatch { hosts, bus: bus.map(Some), name, ..Default::default() })?;
            }
            println!("{} Updated {}", green("✓"), r.name);
        }
        Cmd::Service { cmd: ServiceCmd::Add { repo, name, root, hosts, bus } } => {
            let ws = open_ws(false)?;
            let s = ws.add_service(&ws.find_repo(&repo)?.id, &ServiceInput { name, root_dir: Some(root), hosts, bus: bus.map(Some) })?;
            println!("{} Added service {} ({}). Re-run: otoro analyze {repo}", green("✓"), s.name, short(&s.id, 8));
        }
        Cmd::Remove { repo, yes } => {
            let ws = open_ws(false)?;
            let id = ws.find_repo(&repo)?.id;
            let i = ws.removal_impact(&id)?;
            let name = i["repo"]["name"].as_str().unwrap_or("").to_string();
            println!(
                "{name}: {} connections ({} accepted), {} accepted implementations, {} evidence records",
                i["connections"], i["acceptedConnections"], i["acceptedRealizations"], i["evidence"]
            );
            if !yes {
                println!("{}", yellow("Re-run with --yes to unregister."));
            } else {
                ws.remove_repo(&id)?;
                println!("{} Unregistered {name}. Local Git data was not touched.", green("✓"));
            }
        }
        Cmd::Relocate { repo, path } => {
            let ws = open_ws(false)?;
            let r = ws.relocate_repo(&ws.find_repo(&repo)?.id, &path)?;
            println!("{} {} now points to {}", green("✓"), r.name, r.path);
        }
        Cmd::Analyze { repos, full } => {
            let ws = open_ws(false)?;
            let results = analyze_with_ctrl_c(&ws, &repos, full)?;
            print_results(&results);
            let q = review_queue(&ws)?;
            let c = &q["counts"];
            println!(
                "{}",
                dim(&format!("\nReview queue: {} concept candidates · {} connections · {} need re-review", c["candidates"], c["connections"], c["stale"]))
            );
            if results.iter().any(|r| !r.ok) {
                return Ok(1);
            }
        }
        Cmd::Search { query, json } => {
            let ws = open_ws(false)?;
            let hits = SearchIndex::default().search(&ws, &query.join(" "), &SearchOptions { limit: Some(20), ..Default::default() })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&hits).unwrap_or_default());
            } else if hits.is_empty() {
                println!("{}", dim("No results."));
            } else {
                let rows: Vec<Vec<String>> = hits
                    .iter()
                    .map(|h| {
                        let first = if h.type_ == "concept" { status_badge(h.status.as_deref().unwrap_or("")) } else { dim(&h.type_) };
                        let place = if h.type_ == "concept" {
                            h.context.clone().unwrap_or_default()
                        } else {
                            format!(
                                "{} {}",
                                h.repo_name.clone().unwrap_or_default(),
                                dim(&h.path.as_ref().map(|p| format!("{p}:{}", h.line.unwrap_or(0))).unwrap_or_default())
                            )
                        };
                        vec![first, bold(&h.title), kind_badge(&h.kind), place]
                    })
                    .collect();
                println!("{}", table(&["", "name", "kind", "where"], &rows));
            }
        }
        Cmd::Show { term, json } => {
            let ws = open_ws(false)?;
            let concept = ws.find_concept(&term)?.ok_or_else(|| OtoroError::new("not-found", format!("No concept named \"{term}\"")))?;
            let d = concept_detail(&ws, &concept.id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d).unwrap_or_default());
                return Ok(0);
            }
            let c = &concept;
            let stale = if c.freshness == "stale" { format!(" {}", status_badge("stale")) } else { String::new() };
            let ctx = d["context"]["name"].as_str().map(|n| dim(&format!("  in {n}"))).unwrap_or_default();
            println!("\n{} {} {}{stale}{ctx}", kind_badge(&c.kind), bold(&c.name), status_badge(&c.status));
            if !c.aliases.is_empty() {
                println!("{}{}", dim("aka "), c.aliases.join(", "));
            }
            if !c.definition.is_empty() {
                println!("\n{}", c.definition);
            }
            if let Some(r) = &c.proposal_reason {
                println!("{}", dim(&format!("\n{r}")));
            }
            let rels: Vec<&serde_json::Value> = d["relations"].as_array().into_iter().flatten().filter(|r| r["status"] != "rejected").collect();
            if !rels.is_empty() {
                println!("\n{}", bold("Relations"));
                for r in rels {
                    let arrow = if r["outgoing"] == true { "→" } else { "←" };
                    println!(
                        "  {arrow} {} {} {} {}",
                        cyan(r["type"].as_str().unwrap_or("")),
                        r["other"]["label"].as_str().unwrap_or(""),
                        dim(r["other"]["sublabel"].as_str().unwrap_or("")),
                        status_badge(r["status"].as_str().unwrap_or(""))
                    );
                }
            }
            let evidence = ws.evidence_for("concept", &c.id)?;
            if !evidence.is_empty() {
                println!("\n{}", bold("Evidence"));
                for e in evidence {
                    let repo = ws.get_repo(&e.repo_id).map(|r| r.name).unwrap_or(e.repo_id.clone());
                    let range = if e.end_line != e.start_line { format!("-{}", e.end_line) } else { String::new() };
                    let stale = if e.state == "stale" { format!(" {}", status_badge("stale")) } else { String::new() };
                    println!("  {repo}/{}:{}{range} {}{stale}", e.path, e.start_line, dim(&format!("{} @{}", e.method, short(&e.commit, 7))));
                }
            }
            println!();
        }
        Cmd::Impact { term, depth, candidates, json } => {
            let ws = open_ws(false)?;
            let r = analyze_impact(&ws, &term, Some(depth), candidates)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
                return Ok(0);
            }
            let incl = if candidates { ", including candidates" } else { "" };
            println!("\n{} {} {}\n", bold("Impact of"), otoro(r.start["name"].as_str().unwrap_or("")), dim(&format!("(depth ≤ {depth}{incl})")));
            if !r.origins.is_empty() {
                println!(
                    "{} {}\n",
                    dim("implemented by"),
                    r.origins.iter().map(|o| format!("{}:{}", o.repo_name.clone().unwrap_or_default(), o.label)).collect::<Vec<_>>().join(", ")
                );
            }
            for (dir, title) in [("caller", "↑ callers (upstream)"), ("downstream", "↓ subscribers (downstream)"), ("dependent", "⇠ dependents")] {
                let hits: Vec<_> = r.hits.iter().filter(|h| h.direction == dir).collect();
                if hits.is_empty() {
                    continue;
                }
                println!("{}", bold(title));
                for h in hits {
                    let names = h.concepts.iter().map(|x| x.name.clone()).collect::<Vec<_>>().join(", ");
                    let names = if names.is_empty() { String::new() } else { otoro(&format!("  {names}")) };
                    let inferred = if h.inferred { format!(" {}", yellow("inferred")) } else { String::new() };
                    println!("  {}:{}{names} {}{inferred}", bold(h.node.repo_name.as_deref().unwrap_or("")), h.node.label, dim(&format!("depth {}", h.depth)));
                    for s in h.path.iter().filter(|p| p.counted) {
                        let ev = s.evidence.iter().map(|e| format!("{}:{}@{}", e.path, e.line, short(&e.commit, 7))).collect::<Vec<_>>().join(" ⇄ ");
                        println!("{}", dim(&format!("      via {} {}  {ev}", s.via, s.label)));
                    }
                }
                println!();
            }
            if r.hits.is_empty() {
                println!("{}", dim("No reachable implementation found.\n"));
            }
            for w in r.warnings.iter() {
                println!("{} {}", yellow("!"), w.message);
            }
            if !r.complete {
                println!("{}", yellow("The picture is incomplete — this is not a proof of no impact."));
            }
            println!();
        }
        Cmd::Review => {
            let ws = open_ws(false)?;
            let q = review_queue(&ws)?;
            let st = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
            println!("\n{} ({})", bold("Needs re-review"), q["counts"]["stale"]);
            for x in q["stale"]["connections"].as_array().into_iter().flatten() {
                println!(
                    "  {} {} {}  {}:{} → {}:{}  {}",
                    status_badge("stale"),
                    st(x, "kind"),
                    st(x, "contract"),
                    st(x, "fromRepo"),
                    st(x, "fromSymbol"),
                    st(x, "toRepo"),
                    st(x, "toSymbol"),
                    dim(&st(x, "staleReason"))
                );
            }
            for x in q["stale"]["concepts"].as_array().into_iter().flatten() {
                println!("  {} {} {}", status_badge("stale"), kind_badge(&st(x, "kind")), st(x, "name"));
            }
            for x in q["stale"]["relations"].as_array().into_iter().flatten() {
                println!("  {} {} {} {}", status_badge("stale"), st(&x["from"], "label"), st(x, "type"), st(&x["to"], "label"));
            }
            println!("\n{} ({})", bold("Connection candidates"), q["counts"]["connections"]);
            for x in q["connectionCandidates"].as_array().into_iter().flatten() {
                let k = if x["kind"] == "http" { "HTTP " } else { "Event" };
                println!("  {k} {}  {}:{} → {}:{}", bold(&st(x, "contract")), st(x, "fromRepo"), st(x, "fromSymbol"), st(x, "toRepo"), st(x, "toSymbol"));
            }
            let cands = q["candidates"].as_array().cloned().unwrap_or_default();
            println!("\n{} ({})", bold("Concept candidates"), q["counts"]["candidates"]);
            for x in cands.iter().take(30) {
                let rp = if x["reproposed"] == true { format!(" {}", yellow("re-proposed")) } else { String::new() };
                println!("  {} {} {}{rp}", kind_badge(&st(x, "kind")), st(x, "name"), dim(&format!("score {:.2}", x["score"].as_f64().unwrap_or(0.0))));
            }
            if cands.len() > 30 {
                println!("{}", dim(&format!("  … {} more — open the IDE to review", cands.len() - 30)));
            }
            println!();
        }
        Cmd::Export { output, candidates } => {
            let ws = open_ws(false)?;
            let data = serde_json::to_string_pretty(&export_ontology(&ws, candidates)?).unwrap_or_default();
            match output {
                Some(file) => {
                    std::fs::write(&file, data)?;
                    eprintln!("{} Wrote {file}", green("✓"));
                }
                None => println!("{data}"),
            }
        }
        Cmd::Backup { file } => {
            let ws = open_ws(false)?;
            println!("{} Backup written to {}", green("✓"), ws.backup(&file)?);
        }
        Cmd::Restore { file, force } => {
            if Path::new(&wsdir).join(DB_FILE).exists() && !force {
                return Err(OtoroError::new("exists", format!("A workspace exists at {wsdir}. Use --force to overwrite it.")));
            }
            let ws = Workspace::restore(&file, &wsdir)?;
            println!("{} Restored {} repositories and {} concepts into {wsdir}", green("✓"), ws.list_repos()?.len(), ws.all_concepts()?.len());
        }
        Cmd::Serve(args) => return serve_cmd(&wsdir, &args),
        Cmd::Demo { dir, reset, port, no_open, no_serve, lang } => {
            let dir = dir.map(|d| absolute(&d)).unwrap_or_else(|| home().join(".otoro").join("demo"));
            let locale = if lang == "en" { Locale::En } else { Locale::Ja };
            let ws = otoro_core::demo::create_demo(&dir, reset, Some(locale), &mut |m| println!("{m}"))?;
            if no_serve {
                println!("Workspace: {}", ws.dir);
                return Ok(0);
            }
            serve(ws, port, "127.0.0.1", !no_open)?;
        }
        Cmd::Mcp => otoro_mcp::run(&wsdir)?,
        #[cfg(feature = "desktop")]
        Cmd::Desktop { demo, dev_url } => desktop::run(desktop::CliArgs { workspace: cli.workspace.map(PathBuf::from), demo, dev_url }),
    }
    Ok(0)
}

fn serve_cmd(wsdir: &str, args: &ServeArgs) -> Result<i32> {
    if !args.create && !Path::new(wsdir).join(DB_FILE).exists() {
        println!("{}", yellow(&format!("No workspace at {wsdir}.")));
        println!("Try the demo: {}  ·  or create one: {}", bold("otoro demo"), bold("otoro init"));
        return Ok(1);
    }
    serve(Workspace::open(wsdir, args.create)?, args.port, &args.host, !args.no_open)?;
    Ok(0)
}

fn main() {
    // Behave like other Unix tools when piped into `head`: exit quietly on a closed pipe.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // Finder starts Otoro.app without a terminal and with no arguments (or an old-style -psn_
    // one): open the window. The same binary run from a shell stays the CLI.
    #[cfg(feature = "desktop")]
    if desktop::launched_from_app_bundle() && !std::io::stdin().is_terminal() && std::env::args().skip(1).all(|a| a.starts_with("-psn")) {
        desktop::run(desktop::CliArgs { workspace: None, demo: false, dev_url: None });
    }
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{} {}", red("error"), e.message);
            std::process::exit(1);
        }
    }
}
