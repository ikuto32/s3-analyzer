//! The browser app: `app` (serve it), `site` (build the static site), `assets` (the weapon icons).

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Result};
use clap::Args;

use s3::config::data_dir;
use s3::icons::WeaponIconMatcher;

#[derive(Args, Debug)]
pub(crate) struct AppArgs {
    /// 待ち受けるアドレス
    #[arg(long, default_value = "127.0.0.1:8765")]
    addr: String,
}

pub(crate) fn cmd_app(a: AppArgs) -> Result<()> {
    eprintln!("ブラウザ版: http://{}/  (OBS ではブラウザソースに http://{}/stream.html)", a.addr, a.addr);
    s3::app_server::serve(&a.addr)
}

#[derive(Args, Debug)]
pub(crate) struct SiteArgs {
    /// build: ページ・wasm・ページが読むデータを 1 つのフォルダにまとめる
    #[arg(value_parser = ["build"])]
    action: String,
    /// 書き出し先 (空のフォルダか、前に書き出したサイト)
    #[arg(long, default_value = "dist")]
    out: PathBuf,
    /// コピーの代わりにハードリンクを使う (手元で試すとき。同じドライブのみ)
    #[arg(long)]
    link: bool,
    /// 入れないデータ (カンマ区切り): icons (ブキ・サブ・スペシャル・ギアパワーのアイコンと、ブキのアイコンの対応表。
    /// 入れないサイトは名前で表示する), stages (ステージ図面),
    /// positions (ステージの 3D モデルと位置推定のネットワーク), insights (stat.ink 全体の勝敗モデル)。
    /// stages と positions は、マップと位置推定を無効にしてある間はどのサイトにも入らない
    /// (rust/src/position/mod.rs の ENABLED)
    #[arg(long)]
    without: Option<String>,
    /// 公開用: icons を入れない (マップと位置推定を有効にしたビルドでは stages と positions も入れない)
    #[arg(long)]
    public: bool,
    /// サイトのファイル 1 つの上限 (MiB)。これより大きいファイルは分割して置き、ページが結合します
    /// (Cloudflare Pages は 1 ファイル 25 MiB まで)。0 で分割しない
    #[arg(long, default_value_t = 24)]
    max_file: u64,
}

pub(crate) fn cmd_site(a: SiteArgs) -> Result<()> {
    let root = s3::config::project_root();
    let app = root.join("rust").join("web").join("app");
    let mut without = Vec::new();
    if a.public {
        without.extend([s3::site::Group::Icons, s3::site::Group::Stages, s3::site::Group::Positions]);
    }
    for g in a.without.as_deref().unwrap_or("").split(',').filter(|g| !g.trim().is_empty()) {
        match s3::site::Group::parse(g) {
            Some(s3::site::Group::Core) | None => bail!("--without は icons, stages, positions, insights のいずれかです ({g})"),
            Some(g) if !without.contains(&g) => without.push(g),
            Some(_) => {}
        }
    }
    // (the stage map and the positions are switched off: no site has their files)
    for g in s3::site::off_groups() {
        if !without.contains(&g) {
            without.push(g);
        }
    }
    let t0 = Instant::now();
    let r = s3::site::build(&app, &data_dir(), &a.out, &s3::site::BuildOptions { link: a.link, without, max_file: a.max_file << 20 })?;
    let mb = |b: u64| b as f64 / 1e6;
    println!("サイトを書き出しました: {}  ({:.1} 秒)", a.out.display(), t0.elapsed().as_secs_f64());
    println!("  ページと wasm: {} ファイル {:.1} MB", r.app_files, mb(r.app_bytes));
    println!("  データ: {} ファイル {:.1} MB (圧縮前 {:.1} MB)", r.data_files, mb(r.data_stored), mb(r.data_bytes));
    for (g, n, b) in &r.by_group {
        println!("    {g:10} {n:5} ファイル {:8.1} MB", mb(*b));
    }
    println!("  全部で {} ファイル、いちばん大きいファイル {:.1} MiB{}", r.files, r.largest as f64 / (1u64 << 20) as f64, if a.max_file > 0 { format!(" (上限 {} MiB)", a.max_file) } else { String::new() });
    for (f, n) in &r.split {
        println!("    分割: {f} → {n} 個");
    }
    for (g, n) in &r.left_out {
        println!("    入れなかったデータ: {g} ({n} ファイル。書き出し先に 1 つも残っていないことを確かめました)");
    }
    println!("試すには: node tools/serve.mjs --root {} --port 8770", a.out.display());
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct AssetsArgs {
    /// fetch | status
    #[arg(value_parser = ["fetch", "status"])]
    action: String,
    /// 取得するアイコンのフォルダだけ (カンマ区切り: weapon_flat,skill,subspe)。指定すると WeaponInfoMain.json は取り直さない
    #[arg(long, value_delimiter = ',')]
    only: Option<Vec<String>>,
}

pub(crate) fn cmd_assets(a: AssetsArgs) -> Result<()> {
    if a.action == "fetch" {
        if let Some(o) = &a.only {
            if let Some(bad) = o.iter().find(|x| !s3::assets::ICON_DIRS.contains(&x.as_str())) {
                bail!("--only は {} のどれかです ({bad})", s3::assets::ICON_DIRS.join(", "));
            }
        }
        s3::assets::fetch_assets(a.only.as_deref(), &mut |m: &str| eprintln!("{m}"))?;
    }
    let icons = WeaponIconMatcher::load();
    if icons.available() {
        println!("{} weapon icons in {}", icons.len(), s3::assets::assets_dir().display());
    } else {
        println!("no weapon icons under {}; run `s3 assets fetch`", s3::assets::assets_dir().display());
    }
    Ok(())
}
