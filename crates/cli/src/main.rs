use github_personal_stats_core::{
    ActivityComparison, ActivityMeasure, ActivitySpan, BarGlyphs, BlockSpec, CardData, ChartStyle,
    Column, DEFAULT_ACTIVITY_WINDOWS, DEFAULT_BAR_CELLS, DEFAULT_HEAT_THRESHOLD,
    DEFAULT_LANGUAGE_ROWS, GithubData, GithubGraphqlClient, GithubStatsConfig, MAX_LANGUAGE_ROWS,
    MAX_PADDING, MockGithubClient, OutputKind, aggregate_card_data, build_blocks, compare_activity,
    default_blocks, json::write_github_fixture, parse_blocks, parse_output_kind, render_card,
    render_text_chart, store::read_record, workspace_info,
};
use std::{env, error::Error, fs, path::PathBuf};

const DEFAULT_CARD: &str = "dashboard";
const DEFAULT_OUTPUT: &str = "profile/github-personal-stats.svg";
const DEFAULT_DATA: &str = "github-personal-stats.json";
const DEFAULT_USER: &str = "octo";
const DEFAULT_WIDTH: u32 = 1000;
const DEFAULT_HEIGHT: u32 = 420;
const DEFAULT_THEME: &str = "light";
const DEFAULT_TARGET: &str = "README.md";
const DEFAULT_SECTION: &str = "activity";
const DEFAULT_STAT_ROWS: &str = "stars,commits,prs,issues";
const DEFAULT_METRIC: &str = "current";

/// Cards whose content decides their height. The dashboard and the status cards
/// divide a height they are given, so fitting them to content is meaningless.
const AUTO_HEIGHT_CARDS: [OutputKind; 6] = [
    OutputKind::Stats,
    OutputKind::Languages,
    OutputKind::Streak,
    OutputKind::Heat,
    OutputKind::Metric,
    OutputKind::Activity,
];
const DEFAULT_STREAK_SIDES: &str = "total,longest";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1).collect::<Vec<_>>();
    let command = if args.is_empty() {
        "info".to_owned()
    } else {
        args.remove(0)
    };

    if is_help(&command) || args.iter().any(|arg| is_help(arg)) {
        println!("{}", usage());
        return Ok(());
    }

    match command.as_str() {
        "info" => println!("{}", workspace_info().to_json()),
        "fetch" => fetch(args)?,
        "generate" => generate(args)?,
        "chart" => chart(args)?,
        "update-readme" => update_readme(args)?,
        command => {
            return Err(format!("unsupported command: {command}\n\n{}", usage()).into());
        }
    }

    Ok(())
}

fn is_help(argument: &str) -> bool {
    matches!(argument, "help" | "--help" | "-h")
}

fn usage() -> String {
    format!(
        "github-personal-stats <command> [options]

Commands:
  fetch                   Read a profile once and save it for later renders
  generate                Render a card to an SVG file
  chart                   Render collected activity as an aligned text chart
  update-readme           Rewrite a marked section of a README
  info                    Print workspace information as JSON
  help, --help, -h        Print this message

Fetch options:
  --user <login>          Profile to read (default: {DEFAULT_USER})
  --output <path>         Where to save the profile (default: {DEFAULT_DATA})
  --authored-languages, --author-email, --min-repo-language-share, --custom-language-repo
                          Read as they are for generate; the answers they give
                          are what gets saved

Generate options:
  --user <login>          Profile to read (default: {DEFAULT_USER})
  --card <kind>           dashboard, stats, languages, streak, heat, metric,
                          activity, status, contributions (default: {DEFAULT_CARD})
  --output <path>         Where to write the card (default: {DEFAULT_OUTPUT})
  --width <pixels>        Card width (default: {DEFAULT_WIDTH})
  --height <pixels|auto>  Card height, or auto to fit the content of a stats,
                          languages, streak, heat, or metric card
                          (default: {DEFAULT_HEIGHT})
  --theme <name>          light, dark, transparent (default: {DEFAULT_THEME})
  --font <sans|mono>      Family the text is set in; mono sets it in the face a
                          fenced block of text is set in, and places it more
                          exactly, since the layout measures a character as six
                          tenths of its size either way (default: sans)
  --padding <pixels|auto> Inner margin; pin it to align tiles of differing
                          widths (default: auto, {MAX_PADDING} at most)
  --scale <multiplier>    Display the card larger or smaller than it is laid
                          out, without redrawing it (default: 1)
  --fixture <path>        Read a saved profile instead of the network, whether
                          written by fetch or by hand
  --authored-languages    Count only repositories the profile contributed to
  --author-email <email>  Extra commit email for authorship matching, repeatable
  --hide-language <name>  Language to leave out, repeatable
  --language-alias <name=label>
                          Override a displayed language name, repeatable
  --custom-language-repo <owner/repo>
                          Read custom language bytes from a repository tree, repeatable
  --min-repo-language-share <percent>
                          Ignore a language below this share of one repository

Contribution card options:
  --year <YYYY>           UTC calendar year (default: current)
  --sort <metric>         commits, stars, merged, reviews, issues, months
  --limit <1..100>        SVG project rows (default: 10)
  --json <path>           Save the full selected report
  --private <mode>        Owner-only summary or aliases, requires --output
                          aliases also requires STATS_ALIAS_KEY
  --fixture <path>        Array of contribution query data pages, offline

Panel content options:
  --stat-rows <list>      Ordered stats rows from stars, commits, prs, issues,
                          reviews, repos (default: {DEFAULT_STAT_ROWS})
  --language-rows <count> Languages to list, 1 to {MAX_LANGUAGE_ROWS} (default: {DEFAULT_LANGUAGE_ROWS})
  --streak-sides <left,right>
                          Figures beside the ring from total, longest, current,
                          active (default: {DEFAULT_STREAK_SIDES})
  --metric <name>         Figure drawn by --card metric, from any of the stats
                          or streak names above (default: {DEFAULT_METRIC})

Heat ring options:
  --heat-window <streak|days>
                          Days the ring covers (default: streak)
  --heat-limit <days|none>
                          Cap the ring without shortening the streak (default: none)
  --heat-shape <shape>    segmented, ticks, arcs, bands (default: segmented)
  --heat-threshold <days> Where ticks become arcs (default: {DEFAULT_HEAT_THRESHOLD})
  --heat-scale <scale>    linear, sqrt, log, quantile (default: linear)
  --heat-color <palette>  heat-orange, github-blue, forest, violet, crimson,
                          graphite, one hex value, or four hex values
                          (default: heat-orange)
  --heat-label <template> Ring centre text over {{X}} active days, {{Y}} window
                          days, and {{Z}} the streak in full

Activity options:
  --activity-record <dir> Directory of collected activity, one subdirectory per
                          machine holding dated day files
  --activity-measure <name>
                          Which measure of time to report: agent, editor,
                          imported, or any name in the record (default: agent)
  --activity-windows <recent,baseline>
                          Two spans to compare, each a day count or all
                          (default: 30,all)
  --activity-as-of <YYYY-MM-DD>
                          The day both spans end on, for reporting a period
                          other than the one ending today (default: today)
  --activity-blocks <spec>
                          Text chart blocks, semicolon separated, each written
                          value/dimension with optional settings. Values are
                          lines, time, tokens; dimensions are languages, models,
                          authors, windows; settings are limit, split, authors,
                          time, title, measure. Lines are counted where hours are
                          inferred from them, so lines lead and time=on adds the
                          hours behind any breakdown. Lines are additions only:
                          the editor keeps a row per line that exists, so a
                          deleted line leaves nothing to count. A block naming a
                          measure reads that one, so one chart can hold agent
                          hours beside imported hours; authors=on writes the
                          agent's share of each row beside its bar
                          (default: lines/languages;lines/authors;lines/models)
  --activity-columns <list>
                          Columns in order from name, value, bar, share, aside
                          (default: name,value,bar,share,aside; a column no row
                          fills is not drawn)
  --activity-bar <chars>  Two or three characters for the agent's share, the
                          share no agent wrote, and empty (default: #=-)
  --activity-bar-width <cells>
                          Bar width in characters (default: {DEFAULT_BAR_CELLS})
  --activity-bar-basis <largest|total>
                          Whether a bar's length is measured against the biggest
                          row or the block total (default: largest)
  --activity-dates <on|off>
                          Whether to open with the first and last day the record
                          holds work on (default: on)

Update-readme options:
  --target <path>         README to rewrite (default: {DEFAULT_TARGET})
  --section <name>        Marker name to replace (default: {DEFAULT_SECTION})

Environment:
  GITHUB_TOKEN            Token used for live GitHub data

Card aliases top-langs, top-languages, and coding-activity are accepted.
Ring options are illustrated in docs/user-guide.md.

Rendering never asks GitHub anything, so a set of tiles costs one fetch:
  github-personal-stats fetch --user octo --output octo.json
  github-personal-stats generate --fixture octo.json --card stats  --output stats.svg
  github-personal-stats generate --fixture octo.json --card heat   --output heat.svg"
    )
}

fn fetch(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let user = option_value(&args, "--user").unwrap_or_else(|| DEFAULT_USER.to_owned());
    let output = option_value(&args, "--output").unwrap_or_else(|| DEFAULT_DATA.to_owned());
    let config = with_fetch_options(GithubStatsConfig::new(user)?, &args)?;
    let data = live_github_data(&config)?;

    write_output(PathBuf::from(output), write_github_fixture(&data))?;
    Ok(())
}

/// Options that change what GitHub is asked for rather than what is drawn. Their
/// answers are what a saved profile holds, which is why passing them next to a
/// saved profile is an error rather than a quiet no-op.
const FETCH_OPTIONS: [&str; 4] = [
    "--authored-languages",
    "--author-email",
    "--min-repo-language-share",
    "--custom-language-repo",
];

/// Saving a profile saves the answers to [`FETCH_OPTIONS`], so `fetch` and
/// `generate` have to read them the same way.
fn with_fetch_options(
    mut config: GithubStatsConfig,
    args: &[String],
) -> Result<GithubStatsConfig, Box<dyn Error>> {
    if option_flag(args, "--authored-languages") {
        config = config.with_authored_languages();
    }
    config = config.with_author_emails(option_values(args, "--author-email"));
    config =
        config.with_custom_language_repositories(option_values(args, "--custom-language-repo"))?;
    if let Some(value) = option_value(args, "--min-repo-language-share") {
        config = config.with_min_repo_language_share(&value)?;
    }
    Ok(config)
}

fn contributions(args: &[String]) -> Result<(), Box<dyn Error>> {
    use github_personal_stats_core::contributions::{Report, Scope};
    use std::time::{SystemTime, UNIX_EPOCH};
    let user = option_value(args, "--user").ok_or("specify --user")?;
    let today = github_personal_stats_core::date_from_ordinal(
        (SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() / 86400) as i32,
    );
    let year = option_value(args, "--year")
        .unwrap_or_else(|| today[..4].into())
        .parse()?;
    let scope = match option_value(args, "--private").as_deref() {
        None if !option_flag(args, "--private") => Scope::Public,
        Some("summary") => Scope::Summary,
        Some("aliases") => Scope::Aliases,
        _ => return Err("use --private summary or aliases".into()),
    };
    let output = option_value(args, "--output");
    if scope != Scope::Public && output.is_none() {
        return Err("private reports require an explicit --output".into());
    }
    let path = output.unwrap_or_else(|| "profile/contributions.svg".into());
    let fixture = option_value(args, "--fixture")
        .map(fs::read_to_string)
        .transpose()?;
    let key = env::var("STATS_ALIAS_KEY").ok();
    let report = Report::collect(&user, year, scope, fixture.as_deref(), key.as_deref())?;
    let sort = option_value(args, "--sort").unwrap_or_else(|| "commits".into());
    let limit = option_value(args, "--limit")
        .unwrap_or_else(|| "10".into())
        .parse()?;
    let svg = report.svg(
        &sort,
        limit,
        option_value(args, "--theme").as_deref() == Some("dark"),
    )?;
    if let Some(file) = option_value(args, "--json") {
        if file == path {
            return Err("choose distinct SVG and JSON paths".into());
        }
        write_output(file.into(), report.json())?;
    }
    write_output(path.into(), svg)
}

fn generate(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let card = option_value(&args, "--card").unwrap_or_else(|| DEFAULT_CARD.to_owned());
    if card == "contributions" {
        return contributions(&args);
    }
    let output = option_value(&args, "--output").unwrap_or_else(|| DEFAULT_OUTPUT.to_owned());
    let user = option_value(&args, "--user").unwrap_or_else(|| DEFAULT_USER.to_owned());
    let width = option_value(&args, "--width")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(DEFAULT_WIDTH);
    let requested_height = option_value(&args, "--height");
    let auto_height = requested_height
        .as_deref()
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("auto"));
    let height = requested_height
        .as_deref()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(DEFAULT_HEIGHT);
    let mut config = GithubStatsConfig::new(user)?.with_size(width, height)?;
    if auto_height {
        if !AUTO_HEIGHT_CARDS.contains(&parse_output_kind(&card)?) {
            return Err(format!(
                "auto height fits a card to its content, which only makes sense for {}; \
                 give {card} an explicit height",
                AUTO_HEIGHT_CARDS
                    .iter()
                    .map(|kind| kind.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .into());
        }
        config = config.with_auto_height();
    }
    if let Some(value) = option_value(&args, "--theme") {
        config = config.with_theme(&value)?;
    }
    if let Some(value) = option_value(&args, "--font") {
        config = config.with_typeface(&value)?;
    }
    if let Some(value) = option_value(&args, "--padding") {
        config = config.with_padding(&value)?;
    }
    if let Some(value) = option_value(&args, "--scale") {
        config = config.with_scale(&value)?;
    }
    config = with_fetch_options(config, &args)?;
    config = config.with_hidden_languages(option_values(&args, "--hide-language"));
    config.language_aliases = github_personal_stats_core::custom_languages::LanguageAliases::parse(
        option_values(&args, "--language-alias"),
    )?;
    if let Some(value) = option_value(&args, "--stat-rows") {
        config = config.with_stat_rows(&value)?;
    }
    if let Some(value) = option_value(&args, "--language-rows") {
        config = config.with_language_rows(&value)?;
    }
    if let Some(value) = option_value(&args, "--streak-sides") {
        config = config.with_streak_sides(&value)?;
    }
    if let Some(value) = option_value(&args, "--metric") {
        config = config.with_metric(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-window") {
        config = config.with_heat_window(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-limit") {
        config = config.with_heat_limit(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-shape") {
        config = config.with_heat_shape(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-threshold") {
        config = config.with_heat_threshold(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-scale") {
        config = config.with_heat_scale(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-color") {
        config = config.with_heat_color(&value)?;
    }
    if let Some(value) = option_value(&args, "--heat-label") {
        config = config.with_heat_label(&value);
    }
    let saved = option_value(&args, "--fixture");
    if saved.is_some() {
        let already_answered = FETCH_OPTIONS
            .into_iter()
            .filter(|option| args.iter().any(|argument| argument == option))
            .collect::<Vec<_>>();
        if !already_answered.is_empty() {
            return Err(format!(
                "{} decide what to ask GitHub for, and a saved profile has been asked already; \
                 pass them to fetch instead",
                already_answered.join(" and ")
            )
            .into());
        }
    }
    let kind = parse_output_kind(&card)?;
    let card_data = match kind {
        // An activity card is drawn from the local record and never touches the
        // profile, so it must not ask GitHub for one: this is the only card that
        // renders with no token, no fixture and no network at all.
        OutputKind::Activity | OutputKind::ActivityReadme => {
            CardData::Activity(Box::new(activity_card_fold(&args)?))
        }
        _ => {
            let mut data = github_data(&config, saved)?;
            hide_languages(&mut data, &config.hidden_languages);
            aggregate_card_data(&data, kind, &config.heat_ring)
        }
    };
    let rendered = render_card(&card_data, &config);

    write_output(PathBuf::from(output), rendered)?;
    Ok(())
}

/// Renders the collected activity as text.
fn chart(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let text = activity_chart(&args)?;
    match option_value(&args, "--output") {
        Some(path) => write_output(PathBuf::from(path), text)?,
        None => println!("{}", text.trim_end()),
    }
    Ok(())
}

fn update_readme(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let target =
        PathBuf::from(option_value(&args, "--target").unwrap_or_else(|| DEFAULT_TARGET.to_owned()));
    let section = option_value(&args, "--section").unwrap_or_else(|| DEFAULT_SECTION.to_owned());
    let start = format!("<!--START_SECTION:{section}-->");
    let end = format!("<!--END_SECTION:{section}-->");
    let source = fs::read_to_string(&target)?;

    // A record turns into the chart it describes. Without one there is nothing to
    // say: what used to stand in here was two invented figures, which a reader
    // had no way of telling from the real thing.
    // Fenced as `text` rather than `txt`: GitHub resolves the shorter alias to a
    // language that has a grammar, and colours a chart of lines and percentages
    // as if `##` were a keyword and the legend a comment.
    let replacement = format!("```text\n{}\n```", activity_chart(&args)?.trim_end());
    let updated = replace_section(&source, &start, &end, &replacement)?;

    fs::write(target, updated)?;
    Ok(())
}

/// Reads the record, folds it, and lays out the chart described by the arguments.
fn activity_chart(args: &[String]) -> Result<String, Box<dyn Error>> {
    let mut blocks = match option_value(args, "--activity-blocks") {
        Some(spec) => parse_blocks(&spec)?,
        None => default_blocks(),
    };
    let aliases = github_personal_stats_core::custom_languages::LanguageAliases::parse(
        option_values(args, "--language-alias"),
    )?;
    for block in &mut blocks {
        block.language_aliases = aliases.clone();
    }
    Ok(render_text_chart(
        &build_blocks(&activity_folds(args, &blocks)?, &blocks),
        &chart_style(args)?,
    ))
}

/// The one fold an activity card draws.
///
/// A card shows a single measure over two spans, where a chart can hold several
/// measures side by side, so this asks for the card's measure and nothing else.
/// Without a record there is nothing to draw, and saying so is better than
/// handing back a card that reads `no activity recorded yet` when the record was
/// there all along and only the plumbing was missing.
fn activity_card_fold(args: &[String]) -> Result<ActivityComparison, Box<dyn Error>> {
    let measure = activity_measure(args)?;
    activity_comparisons(args, vec![measure])?
        .pop()
        .ok_or_else(|| "an activity card needs one measure to draw".into())
}

/// One fold per measure the chart reads: the chart's own, then any a block asked
/// for by name. The record is read once and folded repeatedly, since folding is
/// arithmetic over days already in hand while reading is thousands of files.
fn activity_folds(
    args: &[String],
    blocks: &[BlockSpec],
) -> Result<Vec<ActivityComparison>, Box<dyn Error>> {
    let mut measures = vec![activity_measure(args)?];
    for block in blocks {
        let named = block.measure.trim();
        if !named.is_empty() && !measures.iter().any(|held| held.as_str() == named) {
            measures.push(ActivityMeasure::new(named));
        }
    }
    activity_comparisons(args, measures)
}

fn activity_measure(args: &[String]) -> Result<ActivityMeasure, Box<dyn Error>> {
    Ok(match option_value(args, "--activity-measure") {
        Some(name) => ActivityMeasure::new(name.trim()),
        None => ActivityMeasure::default(),
    })
}

fn activity_comparisons(
    args: &[String],
    measures: Vec<ActivityMeasure>,
) -> Result<Vec<ActivityComparison>, Box<dyn Error>> {
    let root = option_value(args, "--activity-record")
        .ok_or("--activity-record is needed to say where the collected activity lives")?;
    let days = read_record(&PathBuf::from(root))?;

    let windows = match option_value(args, "--activity-windows") {
        Some(value) => parse_windows(&value)?,
        None => DEFAULT_ACTIVITY_WINDOWS,
    };
    let as_of = match option_value(args, "--activity-as-of") {
        Some(value) => Some(parse_day(&value)?),
        None => None,
    };
    let hidden = option_values(args, "--hide-language");

    // Keep all languages so the Other row can include every remaining line.
    Ok(measures
        .into_iter()
        .map(|measure| {
            compare_activity(
                &days,
                measure,
                windows,
                as_of.as_deref(),
                usize::MAX,
                &hidden,
            )
        })
        .collect())
}

/// A day the caller named, refused unless it is one.
///
/// Checked here rather than left to the fold, which treats a date it cannot read
/// as no date at all: a mistyped day would then quietly report the present and
/// look like a record that had nothing in the period asked about.
fn parse_day(value: &str) -> Result<String, Box<dyn Error>> {
    let day = value.trim();
    let parts = day.split('-').collect::<Vec<_>>();
    let shaped = matches!(parts.as_slice(), [year, month, date]
        if year.len() == 4
            && month.len() == 2
            && date.len() == 2
            && day.chars().filter(char::is_ascii_digit).count() == 8);
    if !shaped {
        return Err(format!("--activity-as-of {day:?} must be a day, such as 2026-06-30").into());
    }
    Ok(day.to_owned())
}

fn parse_windows(value: &str) -> Result<[ActivitySpan; 2], Box<dyn Error>> {
    let written = value.split(',').map(str::trim).collect::<Vec<_>>();
    let [recent, baseline] = written.as_slice() else {
        return Err(format!(
            "--activity-windows takes two spans separated by a comma, such as 30,all; got {value:?}"
        )
        .into());
    };
    let read = |span: &str| {
        ActivitySpan::parse(span)
            .ok_or_else(|| format!("--activity-windows span {span:?} must be a day count or all"))
    };
    Ok([read(recent)?, read(baseline)?])
}

/// A flag that is either on or off, refusing anything else.
///
/// Refused rather than read as off, because a switch that quietly ignores
/// `--activity-dates yes please` leaves the caller looking for the line they
/// asked for in the wrong place.
fn switched(flag: &str, value: &str) -> Result<bool, Box<dyn Error>> {
    match value.trim() {
        "on" | "true" | "yes" => Ok(true),
        "off" | "false" | "no" => Ok(false),
        other => Err(format!("{flag} {other:?} must be on or off").into()),
    }
}

fn chart_style(args: &[String]) -> Result<ChartStyle, Box<dyn Error>> {
    let mut style = ChartStyle::default();
    if let Some(value) = option_value(args, "--activity-columns") {
        style.columns = value
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(Column::parse)
            .collect::<Result<Vec<_>, _>>()?;
        if style.columns.is_empty() {
            return Err("--activity-columns needs at least one column".into());
        }
    }
    if let Some(value) = option_value(args, "--activity-bar") {
        style.glyphs = BarGlyphs::parse(&value)?;
    }
    if let Some(value) = option_value(args, "--activity-bar-width") {
        style.bar_cells = value
            .trim()
            .parse()
            .map_err(|_| format!("--activity-bar-width {value:?} must be a whole number"))?;
    }
    if let Some(value) = option_value(args, "--activity-dates") {
        style.dates = switched("--activity-dates", &value)?;
    }
    if let Some(value) = option_value(args, "--activity-bar-basis") {
        style.relative_to_largest = match value.trim() {
            "largest" => true,
            "total" => false,
            other => {
                return Err(
                    format!("--activity-bar-basis {other:?} must be largest or total").into(),
                );
            }
        };
    }
    Ok(style)
}

fn github_data(
    config: &GithubStatsConfig,
    path: Option<String>,
) -> Result<GithubData, Box<dyn Error>> {
    match path {
        Some(path) => saved_github_data(&path),
        None => live_github_data(config),
    }
}

fn saved_github_data(path: &str) -> Result<GithubData, Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let config = GithubStatsConfig::new("fixture")?;
    Ok(
        <MockGithubClient as github_personal_stats_core::GithubClient>::fetch_user_data(
            &MockGithubClient::success(content),
            &config,
        )?,
    )
}

fn live_github_data(config: &GithubStatsConfig) -> Result<GithubData, Box<dyn Error>> {
    Ok(
        <GithubGraphqlClient as github_personal_stats_core::GithubClient>::fetch_user_data(
            &GithubGraphqlClient::new("https://api.github.com/graphql"),
            config,
        )?,
    )
}

fn replace_section(
    source: &str,
    start: &str,
    end: &str,
    replacement: &str,
) -> Result<String, Box<dyn Error>> {
    let start_index = source
        .find(start)
        .ok_or_else(|| format!("missing section marker: {start}"))?;
    let content_start = start_index + start.len();
    let end_offset = source[content_start..]
        .find(end)
        .ok_or_else(|| format!("missing section marker: {end}"))?;
    let end_index = content_start + end_offset;

    Ok(format!(
        "{}{}\n{}\n{}{}",
        &source[..start_index],
        start,
        replacement,
        end,
        &source[end_index + end.len()..]
    ))
}

fn write_output(path: PathBuf, content: String) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn hide_languages(data: &mut GithubData, hidden_languages: &[String]) {
    if hidden_languages.is_empty() {
        return;
    }
    data.languages.retain(|language| {
        !hidden_languages
            .iter()
            .any(|hidden| hidden.eq_ignore_ascii_case(&language.name))
    });
}

fn option_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find_map(|window| (window[0] == name).then(|| window[1].clone()))
}

fn option_values(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|window| window[0] == name)
        .map(|window| window[1].clone())
        .collect()
}

fn option_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| arg == name)
}
