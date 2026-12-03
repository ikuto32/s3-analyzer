//! The `s3` command line (`s3 --help` lists the commands). Each command is in the module of what
//! it is for, with its arguments next to it:
//!
//!   analyze   reading recordings (`analyze`) and checking a reader (`bench`, `calibrate`, `ocr`)
//!   live      a capture device or stream as it plays (`live`)
//!   output    from analysis files to what goes out (`clips`, `payload`, `upload`, `report`, `compare`)
//!   position  stage positions (`positions`, `position`)
//!   survey    ground truth for the stage models from survey walks (`survey scan|probe|walk|frames`)
//!   learn     learning the readers and models (`glyphs`, `gear`, `icons`, `evaluate`, `stats`)
//!   app       the browser app (`app`, `site`, `assets`)
//!   common    the reading options and helpers several commands share

mod analyze;
mod app;
mod common;
mod learn;
mod live;
mod output;
mod position;
mod survey;

use clap::{Parser, Subcommand};

use analyze::*;
use app::*;
use learn::*;
use live::*;
use output::*;
use position::*;
use survey::*;

#[derive(Parser, Debug)]
#[command(name = "s3", version, about = "Splatoon 3 capture analyzer: battle extraction, stat.ink payloads, clips and analysis")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// 録画を解析して試合データを抽出
    Analyze(AnalyzeArgs),
    /// キャプチャデバイス/URLを読み取り、試合が終わるたびに振り返りを出す
    Live(LiveArgs),
    /// 試合ごとの切り抜き動画を作成
    Clips(ClipsArgs),
    /// stat.ink 投稿JSONを作成
    Payload(PayloadArgs),
    /// 投稿JSONを stat.ink にアップロード
    Upload(UploadArgs),
    /// 戦績分析とアドバイス
    Report(ReportArgs),
    /// 抽出結果を stat.ink エクスポートと比較 (精度検証)
    Compare(CompareArgs),
    /// 指定時刻のフレームでHUD領域を確認
    Calibrate(CalibrateArgs),
    /// デコード速度と解析コストを計測
    Bench(BenchArgs),
    /// 画像ファイル(切り出し済み)を OCR にかけて結果を表示 (調整用)
    Ocr(OcrArgs),
    /// ブキアイコン素材 (Leanny/splat3) の取得・確認
    Assets(AssetsArgs),
    /// 録画の区間をステージの3Dモデルに照合して位置を求める (位置推定の確認用)
    Position(PositionArgs),
    /// 試合 JSON の位置とやられた場所を、いまの 3D モデルで求め直す (試合の解析はやり直さない)
    Positions(PositionsArgs),
    /// さんぽで歩いた録画から位置推定モデルの正解を作る・モデルを採点する (scan / probe / walk / frames)
    Survey(SurveyArgs),
    /// HUD の字形テンプレート (OCR の代わり) を作る・確かめる
    Glyphs(GlyphsArgs),
    /// ブラウザ版 (キャプチャも解析もページの中) を配信する: http://127.0.0.1:8765/ を開くか OBS のブラウザソースに
    App(AppArgs),
    /// stat.ink の全体の試合 (CSV アーカイブ) と自分の試合 (エクスポート) を取り込み、勝敗の分析に使う
    Stats(StatsArgs),
    /// 試合中の評価値 (勝率と、その要因) のモデルを録画の解析から作る・確かめる
    Evaluate(EvaluateArgs),
    /// スコアボードのブキとスペシャルのアイコンの読み取りを、stat.ink の試合で名前のついた切り抜きから学ぶ
    Icons(IconsArgs),
    /// ギアの読み取り (マップ・やられた画面・試合後のギア画面) を学ぶ・画像で確かめる
    Gear(GearArgs),
    /// ブラウザ版を静的サイト (サーバーなしで動く。GitHub Pages などに置ける) として書き出す
    Site(SiteArgs),
}

fn main() {
    let cli = Cli::parse();
    let r = match cli.cmd {
        Cmd::Analyze(a) => cmd_analyze(a),
        Cmd::Live(a) => cmd_live(a),
        Cmd::Clips(a) => cmd_clips(a),
        Cmd::Payload(a) => cmd_payload(a),
        Cmd::Upload(a) => cmd_upload(a),
        Cmd::Report(a) => cmd_report(a),
        Cmd::Compare(a) => cmd_compare(a),
        Cmd::Calibrate(a) => cmd_calibrate(a),
        Cmd::Bench(a) => cmd_bench(a),
        Cmd::Ocr(a) => cmd_ocr(a),
        Cmd::Assets(a) => cmd_assets(a),
        Cmd::Position(a) => cmd_position(a),
        Cmd::Positions(a) => cmd_positions(a),
        Cmd::Survey(a) => cmd_survey(a),
        Cmd::Glyphs(a) => cmd_glyphs(a),
        Cmd::Stats(a) => cmd_stats(a),
        Cmd::Evaluate(a) => cmd_evaluate(a),
        Cmd::Icons(a) => cmd_icons(a),
        Cmd::Gear(a) => cmd_gear(a),
        Cmd::Site(a) => cmd_site(a),
        Cmd::App(a) => cmd_app(a),
    };
    if let Err(e) = r {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}
