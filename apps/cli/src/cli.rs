//! The command line (docs/control.md, The `mint` CLI table).

use std::path::PathBuf;

use clap::{ArgGroup, Args, Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "mint", version, about = "Mint Studio from the command line: library, analysis, stems, crates, suggestions, export and offline render")]
pub struct Cli {
    /// The app data dir (default: the app's, or MINT_STUDIO_DATA_DIR).
    #[arg(long, global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,
    /// One control-response per line on stdout, nothing else.
    #[arg(long, global = true)]
    pub json: bool,
    /// Never attach to a running app; run in this process.
    #[arg(long, global = true)]
    pub headless: bool,
    /// Lift the Booth rules (sent in hello).
    #[arg(long, global = true)]
    pub allow_live: bool,
    /// Job commands return the job id at once (attached only).
    #[arg(long, global = true)]
    pub detach: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// List registry commands (app.commands).
    Commands {
        namespace: Option<String>,
        #[arg(long)]
        text: Option<String>,
    },
    /// Describe a command: params schema, flags, keys, calls (app.describe).
    Describe { id: String },
    #[command(subcommand)]
    Library(LibraryCommand),
    #[command(subcommand)]
    Crate(CrateCommand),
    #[command(subcommand)]
    Track(TrackCommand),
    /// Analyse tracks or files (analysis.run); unknown files are added to the library.
    Analyze(AnalyzeArgs),
    #[command(subcommand)]
    Stems(StemsCommand),
    #[command(subcommand)]
    Source(SourceCommand),
    /// Rank tracks to play next (library.suggest).
    Suggest(SuggestArgs),
    #[command(subcommand)]
    Set(SetCommand),
    /// Render a track or one of its edit lists to a WAV file (export.track).
    Render(RenderArgs),
    /// Run any registry command: -c '<command> [<params json>]'.
    Run {
        #[arg(short = 'c', value_name = "COMMAND [PARAMS]")]
        command: String,
        /// Checks only; lists the owner calls it would make.
        #[arg(long)]
        dry_run: bool,
    },
    /// Run a JSON-lines script atomically (app.script); `-` reads stdin.
    Script { file: String },
    /// Serve the MCP server over stdio.
    Mcp(McpArgs),
}

#[derive(Subcommand, Debug)]
pub enum LibraryCommand {
    /// Scan a source, or every source that keeps an index (library.scan).
    Scan {
        plugin_id: Option<String>,
        #[arg(long)]
        full: bool,
    },
    /// Search the library (library.search).
    Search {
        text: Option<String>,
        /// A library-rule as JSON.
        #[arg(long, value_name = "RULE_JSON")]
        filter: Option<String>,
        /// A sort field, `field` or `field:desc`.
        #[arg(long)]
        sort: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
        #[arg(long = "crate", value_name = "CRATE")]
        crate_: Option<String>,
    },
    /// Track details (track.show).
    Show {
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Import rekordbox XML (library.import_rekordbox).
    ImportRekordbox {
        xml: PathBuf,
        #[arg(long, value_parser = ["merge", "prefer-xml", "keep-library"])]
        on_conflict: Option<String>,
        /// `<from>=<to>` path prefix mapping.
        #[arg(long = "map", value_name = "FROM=TO")]
        map: Vec<String>,
        #[arg(long, allow_hyphen_values = true)]
        offset_ms: Option<f64>,
        #[arg(long)]
        keep_analysis_grids: bool,
        #[arg(long, value_name = "FOLDER")]
        into: Option<String>,
    },
    /// Export rekordbox XML (library.export_rekordbox).
    ExportRekordbox {
        xml: PathBuf,
        #[arg(long = "crate", value_name = "CRATE")]
        crates: Vec<String>,
        #[arg(long)]
        tags_to_comment: bool,
    },
    /// Export for club: files, rekordbox XML and rendered edits (export.club).
    ExportClub {
        target: PathBuf,
        #[arg(long = "crate", value_name = "CRATE")]
        crates: Vec<String>,
        #[arg(long, value_parser = ["cdj-safe", "any"])]
        profile: Option<String>,
        #[arg(long)]
        render_edits: bool,
        #[arg(long)]
        skip_unsupported: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum CrateCommand {
    /// The crate tree (crate.list).
    List,
    /// New crate, or folder with --folder; missing parent folders are created (crate.create).
    Create {
        path: String,
        #[arg(long)]
        folder: bool,
    },
    /// Add tracks to a crate (crate.add).
    Add {
        #[arg(value_name = "CRATE")]
        crate_: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// Remove tracks from a crate (crate.remove).
    Remove {
        #[arg(value_name = "CRATE")]
        crate_: String,
        #[arg(required = true)]
        tracks: Vec<String>,
    },
    /// New smart crate, or new rules for an existing one (crate.create_smart, crate.rules).
    Smart {
        path: String,
        /// A library-rule (group or single rule) as JSON.
        #[arg(long, value_name = "RULE_JSON")]
        rule: String,
        #[arg(long, requires = "sort")]
        limit: Option<u32>,
        #[arg(long, requires = "limit")]
        sort: Option<String>,
    },
    /// Build a crate from tracks, a query or a suggestion chain (crate.build).
    Build(BuildArgs),
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("source").required(true).args(["tracks", "query", "chain"])))]
pub struct BuildArgs {
    pub path: String,
    #[arg(long, num_args = 1..)]
    pub tracks: Vec<String>,
    /// A library-query as JSON.
    #[arg(long, value_name = "QUERY_JSON")]
    pub query: Option<String>,
    /// The seed track of a suggestion chain.
    #[arg(long, value_name = "SEED", requires = "length")]
    pub chain: Option<String>,
    #[arg(long)]
    pub length: Option<u32>,
    #[arg(long, value_name = "CRATE")]
    pub from: Option<String>,
    #[arg(long, value_parser = ["any", "keep", "up", "down"])]
    pub direction: Option<String>,
    #[arg(long, value_parser = ["subtle", "club", "wild"])]
    pub bold: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum TrackCommand {
    /// Add or remove tags `<category>/<tag>`; unknown ones are created (track.tag).
    Tag {
        #[arg(required = true)]
        tracks: Vec<String>,
        #[arg(long, value_name = "CATEGORY/TAG")]
        add: Vec<String>,
        #[arg(long, value_name = "CATEGORY/TAG")]
        remove: Vec<String>,
    },
    /// Rate tracks 0-5 (track.rate).
    Rate {
        /// The tracks, then the rating.
        #[arg(required = true, num_args = 2..)]
        args: Vec<String>,
    },
    /// Saved cues and loops, or replace them with --set (track.cues, track.cues.put).
    Cues {
        track: String,
        #[arg(long, value_name = "CUES_JSON")]
        set: Option<String>,
    },
    /// Save an edit list: regions in bars of the track's grid, bar 1 starting at its first downbeat, played in the
    /// order given (track.edit.put).
    Edit {
        track: String,
        #[arg(long)]
        name: String,
        /// A region: its first bar and how many bars, e.g. `1:8`.
        #[arg(long = "bars", value_name = "START:COUNT", required = true)]
        bars: Vec<String>,
        /// Replace this edit list of the track instead of saving a new one.
        #[arg(long, value_name = "EDIT")]
        uid: Option<String>,
    },
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("what").required(true).args(["tracks", "crate_", "all"])))]
pub struct AnalyzeArgs {
    pub tracks: Vec<String>,
    #[arg(long = "crate", value_name = "CRATE")]
    pub crate_: Option<String>,
    #[arg(long)]
    pub all: bool,
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=16))]
    pub jobs: Option<u8>,
    #[arg(long)]
    pub force: bool,
}

#[derive(Subcommand, Debug)]
pub enum StemsCommand {
    /// Stem setup status (stems.status).
    Status,
    /// Plan, accept licences and install models and runtime (stems.setup.*).
    Setup {
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        analysis: bool,
        #[arg(long)]
        accept_license: bool,
    },
    /// Split tracks or files into stems (stems.split).
    Split(SplitArgs),
}

#[derive(Subcommand, Debug)]
pub enum SourceCommand {
    /// Give a source plugin a folder to read, as the app's folder picker does (library.source.grant; needs the app).
    Grant { plugin_id: String, dir: PathBuf },
    /// Take a granted folder from a source plugin (library.source.revoke; needs the app).
    Revoke { plugin_id: String, dir: PathBuf },
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("what").required(true).args(["tracks", "crate_"])))]
pub struct SplitArgs {
    pub tracks: Vec<String>,
    #[arg(long = "crate", value_name = "CRATE")]
    pub crate_: Option<String>,
    #[arg(long)]
    pub model: Option<String>,
    #[arg(long)]
    pub analyze: bool,
}

#[derive(Args, Debug)]
pub struct SuggestArgs {
    pub track: Option<String>,
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=4))]
    pub deck: Option<u8>,
    #[arg(long = "crate", value_name = "CRATE")]
    pub crate_: Option<String>,
    #[arg(long)]
    pub limit: Option<u32>,
    #[arg(long, value_parser = ["any", "keep", "up", "down"])]
    pub direction: Option<String>,
    #[arg(long, value_parser = ["subtle", "club", "wild"])]
    pub bold: Option<String>,
    #[arg(long)]
    pub require_stems: bool,
}

#[derive(Subcommand, Debug)]
pub enum SetCommand {
    /// Plan a set from a crate or tracks and save it (set.plan).
    Plan(PlanArgs),
    /// Show a set by uid or unique name (set.show).
    Show { set: String },
    /// Render a set to a WAV file (export.set).
    Render {
        set: String,
        #[arg(short = 'o', value_name = "FILE")]
        output: PathBuf,
        #[arg(long, value_parser = ["44100", "48000", "96000"])]
        rate: Option<String>,
        #[arg(long, value_parser = ["16", "24"])]
        bits: Option<String>,
    },
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("what").required(true).args(["crate_", "tracks"])))]
pub struct PlanArgs {
    pub name: String,
    #[arg(long = "crate", value_name = "CRATE")]
    pub crate_: Option<String>,
    #[arg(long, num_args = 1..)]
    pub tracks: Vec<String>,
    /// automix-arrangement options as JSON.
    #[arg(long, value_name = "JSON")]
    pub options: Option<String>,
    #[arg(long)]
    pub seed: Option<u32>,
}

#[derive(Args, Debug)]
pub struct RenderArgs {
    pub track: String,
    /// An edit list by uid or name.
    #[arg(long)]
    pub edit: Option<String>,
    #[arg(short = 'o', value_name = "FILE")]
    pub output: PathBuf,
    #[arg(long, value_parser = ["44100", "48000", "96000"])]
    pub rate: Option<String>,
    #[arg(long, value_parser = ["16", "24"])]
    pub bits: Option<String>,
}

#[derive(Args, Debug)]
pub struct McpArgs {
    /// Allow write tools and write commands.
    #[arg(long)]
    pub allow_write: bool,
    /// A folder the client may read and write paths in.
    #[arg(long = "grant", value_name = "DIR")]
    pub grants: Vec<PathBuf>,
}
