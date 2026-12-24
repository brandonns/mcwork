//! mc-release: take the Minecraft server on lilith from one pushed version of this pack to the next.
//!
//!   check    nobody online, then a full copy of the running server to C:\mc\archive
//!   restart  wait until GitHub serves this commit, stop cleanly over RCON, start, compare the mods
//!   status   who is online and whether the server's mods are the ones in this commit (changes nothing)
//!
//! `check` goes before `git push`, `restart` right after it: launchers read the pack from main at every
//! start, so a server left on the old mods turns players away. Undoing it: server/ROLLBACK.md.
//! Run by hand or by a release; a few MB, only while it runs. It replaces doing these steps by hand.
//! The server is never killed: if it does not stop by itself, this gives up and says so.

use std::collections::BTreeSet;
use std::process::{Command, exit};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// A release step is cut off after 15 minutes, so each wait has its own end well inside that.
const PUBLISHED: u64 = 330;
const STOPPED: u64 = 120;
const STARTED: u64 = 200;

type Res<T> = Result<T, String>;

/// The live server, unless a rehearsal on a scratch copy says otherwise.
fn var(k: &str, live: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| live.into())
}
fn dir() -> String {
    var("MC_DIR", r"C:\mc\server")
}
fn task() -> String {
    var("MC_TASK", "Minecraft")
}

fn run(prog: &str, args: &[&str]) -> Res<Vec<u8>> {
    let o = Command::new(prog).args(args).output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        return Ok(o.stdout);
    }
    Err(format!("{prog}: {} {}", String::from_utf8_lossy(&o.stdout).trim(), String::from_utf8_lossy(&o.stderr).trim()))
}
fn text(prog: &str, args: &[&str]) -> Res<String> {
    run(prog, args).map(|b| String::from_utf8_lossy(&b).trim().to_string())
}
/// One line for lilith's cmd.exe.
fn lilith(line: &str) -> Res<String> {
    text("ssh", &["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "lilith", line])
}
fn rcon(line: &str) -> Res<String> {
    let c = var("MC_RCON", "lilith-power mc");
    let mut c = c.split(' ');
    let prog = c.next().unwrap_or_default();
    text(prog, &[c.collect::<Vec<_>>(), vec![line]].concat())
}

/// "There are 0 of a max of 17 players online:"
fn count(list: &str) -> Option<u32> {
    list.strip_prefix("There are ")?.split(' ').next()?.parse().ok()
}
fn players() -> Res<u32> {
    let l = rcon("list")?;
    count(&l).ok_or(format!("unexpected answer to list: {l}"))
}

/// The files of the pack in this commit.
fn pack() -> Res<Vec<String>> {
    Ok(text("git", &["ls-tree", "-r", "--name-only", "HEAD", "pack.toml", "index.toml", "mods/"])?.lines().map(String::from).collect())
}
fn committed(file: &str) -> Res<Vec<u8>> {
    run("git", &["show", &format!("HEAD:{file}")])
}

/// The jar a mods/*.pw.toml puts on the server; None if it is for the client only.
fn jar(toml: &str) -> Option<String> {
    let get = |k: &str| toml.lines().find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('=')).map(|v| v.trim().trim_matches('"').to_string());
    if get("side").as_deref() == Some("client") { None } else { get("filename") }
}

/// What differs between the server's mods folder and this commit; empty if nothing does.
fn difference() -> Res<String> {
    let mut want = BTreeSet::new();
    for f in pack()?.iter().filter(|f| f.starts_with("mods/")) {
        want.extend(jar(&String::from_utf8_lossy(&committed(f)?)));
    }
    if want.is_empty() {
        return Err("no mods in this commit".into());
    }
    let have: BTreeSet<String> = lilith(&format!(r"dir /b {}\mods\*.jar", dir()))?.lines().map(|l| l.trim().to_string()).collect();
    let list = |a: &BTreeSet<String>, b: &BTreeSet<String>| a.difference(b).cloned().collect::<Vec<_>>().join(", ");
    let (missing, extra) = (list(&want, &have), list(&have, &want));
    println!("mods: {} on the server, {} in this commit", have.len(), want.len());
    Ok(if want == have { String::new() } else { format!("missing: [{missing}] not in this commit: [{extra}]") })
}

fn running() -> Res<bool> {
    Ok(lilith(&format!("schtasks /query /tn {} /fo csv /nh", task()))?.contains("Running"))
}

/// Tries until it says true or the time is up.
fn until(secs: u64, mut done: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    loop {
        if done() {
            return true;
        }
        if t.elapsed().as_secs() >= secs {
            return false;
        }
        sleep(Duration::from_secs(5));
    }
}

fn check() -> Res<()> {
    match players()? {
        0 => println!("nobody is online"),
        n => return Err(format!("{n} online, so nothing was started. Try again when they have left")),
    }
    let to = format!(r"C:\mc\archive\before-{}", text("date", &["+%Y-%m-%d-%H%M%S"])?);
    let from = dir();
    let copied = rcon("save-off").and_then(|_| rcon("save-all flush")).and_then(|_| {
        // Not the map tiles and other backups: big, and not needed to go back.
        lilith(&format!(r"robocopy {from} {to} /E /XD {from}\bluemap {from}\simplebackups {from}\logs /XF session.lock /NFL /NDL /NP /NJH /R:2 /W:2 /MT:4 & if errorlevel 8 (exit 1) else (dir {to}\world\level.dat {to}\packwiz.json >nul)"))
    });
    // Whatever became of the copy, the server has to save again.
    if !until(60, || rcon("save-on").is_ok()) {
        return Err("COULD NOT TURN SAVING BACK ON. Run: lilith-power mc save-on".into());
    }
    println!("{}\nbackup: {to}", copied?);
    Ok(())
}

fn published() -> Res<()> {
    let url = var("MC_PACK", "https://raw.githubusercontent.com/brandonns/mcwork/main");
    let mut left = Vec::new();
    for f in pack()? {
        left.push((committed(&f)?, f));
    }
    // GitHub keeps serving the old files for up to five minutes after a push.
    // One file per try until that one is right: asking for all of them each time could get us rate-limited.
    if until(PUBLISHED, || {
        while let Some((want, f)) = left.last() {
            if run("curl", &["-sf", "-m", "20", &format!("{url}/{f}")]).as_ref() != Ok(want) {
                return false;
            }
            left.pop();
        }
        true
    }) {
        println!("pack: {url} serves this commit");
        return Ok(());
    }
    Err(format!("{url} still serves other files ({}), so the server was left alone. Is the push done? Then run this again", left[left.len() - 1].1))
}

fn stop() -> Res<()> {
    if !running()? {
        println!("server: not running");
        return Ok(());
    }
    if players()? > 0 {
        rcon("say Restarting for mod updates in one minute. Close the game and start it again afterwards.")?;
        sleep(Duration::from_secs(60));
    }
    let _ = rcon("stop"); // it may hang up before it answers
    // The task ends when java has ended, so no jar is in use after this.
    if until(STOPPED, || running() == Ok(false)) {
        println!("server: stopped");
        return Ok(());
    }
    Err("the server did not stop in time. It was not killed; look at it before doing anything else".into())
}

fn restart() -> Res<()> {
    published()?;
    let mut diff = String::new();
    // Twice at most: the start script fetches the pack itself and could still get an old file.
    for _ in 0..2 {
        stop()?;
        lilith(&format!("schtasks /run /tn {}", task()))?;
        // RCON opens after the world has loaded.
        if !until(STARTED, || players().is_ok()) {
            return Err(format!(r"the server does not answer after the start. Look at {}\logs\latest.log; going back: server/ROLLBACK.md", dir()));
        }
        println!("server: answers");
        diff = difference()?;
        if diff.is_empty() {
            println!("mods: right");
            return Ok(());
        }
        println!("mods: {diff}");
    }
    Err(format!("the server runs, but with other mods than this commit: {diff}"))
}

fn status() -> Res<()> {
    println!("players: {}", players()?);
    let d = difference()?;
    println!("mods: {}", if d.is_empty() { "right" } else { &d });
    Ok(())
}

fn main() {
    let r = match std::env::args().nth(1).as_deref() {
        Some("check") => check(),
        Some("restart") => restart(),
        Some("status") => status(),
        _ => Err("usage: server/release check|restart|status".into()),
    };
    if let Err(e) = r {
        eprintln!("mc-release: {e}");
        exit(1);
    }
}

#[test]
fn reads() {
    assert_eq!(count("There are 0 of a max of 17 players online: "), Some(0));
    assert_eq!(count("There are 12 of a max of 17 players online: a, b"), Some(12));
    assert_eq!(count("Unknown command"), None);
    assert_eq!(jar("name = \"x\"\nfilename = \"[neo]x-1.jar\"\nside = \"both\"\n").as_deref(), Some("[neo]x-1.jar"));
    assert_eq!(jar("filename = \"x.jar\"\nside = \"client\"\n"), None);
}
