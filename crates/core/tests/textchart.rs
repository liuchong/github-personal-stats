//! Laying out a chart in characters.
//!
//! These tests are mostly about alignment, which is the one thing a text chart
//! cannot be approximately right about: it will be read in a monospace font, and
//! a column that is a character short in one row makes the whole block look
//! broken. So they check column positions rather than just the presence of words.

use github_personal_stats_core::{
    ActivityMeasure, ActivitySpan, Author, BarGlyphs, BlockSpec, ChartBlock, ChartRow, ChartRows,
    ChartStyle, ChartSummary, ChartValue, Column, DayBucket, MEASURE_AGENT, MEASURE_IMPORTED,
    UNKNOWN_LANGUAGE, build_blocks, compare_activity, default_blocks, format_duration_aligned,
    parse_blocks, render_text_chart,
};

fn block() -> ChartBlock {
    ChartBlock::new("TIME BY LANGUAGE")
        .with_summary(ChartSummary::new("Total", "91 hrs 46 mins", "last 30 days"))
        .with_rows(
            vec![
                ChartRow::new("Markdown", "45 hrs 23 mins", 163_380),
                ChartRow::new("Go", "41 hrs 13 mins", 148_380),
                ChartRow::new("TypeScript", "5 hrs 10 mins", 18_600),
            ],
            330_360,
        )
}

/// The column positions of every non-space run in a line, which is what a reader
/// actually perceives as alignment.
fn columns(line: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut inside = false;
    for (index, character) in line.chars().enumerate() {
        if character == ' ' {
            inside = false;
        } else if !inside {
            starts.push(index);
            inside = true;
        }
    }
    starts
}

#[test]
fn every_row_puts_its_columns_in_the_same_place() {
    let text = render_text_chart(&[block()], &ChartStyle::default());
    let rows = text
        .lines()
        .filter(|line| {
            line.starts_with("Markdown") || line.starts_with("Go") || line.starts_with("TypeScript")
        })
        .collect::<Vec<_>>();

    assert_eq!(rows.len(), 3, "{text}");

    // The bar and the share start at the same offset in all three rows, which is
    // only true if the name and value columns were padded to their widest cell.
    let first = columns(rows[0]);
    for row in &rows[1..] {
        let held = columns(row);
        assert_eq!(
            held.last(),
            first.last(),
            "the share column moved between rows\n{text}"
        );
    }
}

#[test]
fn a_long_name_widens_the_column_for_every_row() {
    let narrow = render_text_chart(&[block()], &ChartStyle::default());
    let mut wider = block();
    wider.rows[0].name = "ProtocolBuffersDefinition".to_owned();
    let wide = render_text_chart(&[wider], &ChartStyle::default());

    let narrow_go = narrow.lines().find(|line| line.starts_with("Go")).unwrap();
    let wide_go = wide.lines().find(|line| line.starts_with("Go")).unwrap();

    assert!(
        wide_go.len() > narrow_go.len(),
        "a longer name in one row has to push every row's later columns right\n{wide}"
    );
}

#[test]
fn values_line_up_on_their_last_digit() {
    let text = render_text_chart(&[block()], &ChartStyle::default());
    let lines = text
        .lines()
        .filter(|line| line.contains("hrs"))
        .collect::<Vec<_>>();

    let ends = lines
        .iter()
        .map(|line| line.find("hrs").unwrap() + 3)
        .collect::<Vec<_>>();

    assert!(
        ends.windows(2).all(|pair| pair[0] == pair[1]),
        "durations must be right aligned so the hours sit above each other\n{text}"
    );
}

#[test]
fn a_bar_is_as_long_as_the_row_is_large() {
    let style = ChartStyle {
        bar_cells: 10,
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[block()], &style);
    let leader = text.lines().find(|line| line.contains("Markdown")).unwrap();
    let smallest = text
        .lines()
        .find(|line| line.contains("TypeScript"))
        .unwrap();

    assert_eq!(
        leader.matches('#').count(),
        10,
        "the largest row fills the bar\n{text}"
    );
    assert!(
        smallest.matches('#').count() <= 2,
        "a row an eighth the size of the leader gets about an eighth of the bar\n{text}"
    );
}

#[test]
fn a_divided_row_shows_the_split_inside_its_bar() {
    let divided = ChartBlock::new("LINES BY LANGUAGE")
        .with_rows(
            vec![ChartRow::new("Rust", "1,000", 1_000).divided(750, 250)],
            1_000,
        )
        .divided_into("agent", "unattributed");
    let style = ChartStyle {
        bar_cells: 20,
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[divided], &style);

    assert!(text.contains("###############====="), "{text}");
    // The legend only appears when something was actually divided, so a chart of
    // durations is not annotated with a split it does not have.
    assert!(text.contains("# agent"), "{text}");
    assert!(!render_text_chart(&[block()], &style).contains("# agent"));

    // A block that divides without saying what its parts are gets no key, since
    // a key naming nothing would be worse than none.
    let unnamed = ChartBlock::new("LINES BY LANGUAGE").with_rows(
        vec![ChartRow::new("Rust", "1,000", 1_000).divided(750, 250)],
        1_000,
    );
    assert!(!render_text_chart(&[unnamed], &style).contains("agent"));
}

#[test]
fn a_chart_with_no_bar_in_it_is_not_given_a_key_to_one() {
    let divided = ChartBlock::new("LINES BY LANGUAGE")
        .with_rows(
            vec![ChartRow::new("Rust", "1,000", 1_000).divided(750, 250)],
            1_000,
        )
        .divided_into("agent", "unattributed");
    let narrow = ChartStyle {
        columns: vec![Column::Name, Column::Value, Column::Share],
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[divided], &narrow);

    assert!(text.contains("Rust"), "{text}");
    assert!(
        !text.contains("# agent"),
        "the key names characters no row drew\n{text}"
    );
}

#[test]
fn the_bar_characters_are_a_choice() {
    let style = ChartStyle {
        glyphs: BarGlyphs::parse(">~-").unwrap(),
        bar_cells: 8,
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[block()], &style);

    assert!(text.contains(">>>>>>>>"), "{text}");
    assert!(!text.contains('#'), "{text}");
}

#[test]
fn two_characters_are_accepted_for_a_chart_with_nothing_to_divide() {
    let glyphs = BarGlyphs::parse("*.").unwrap();

    assert_eq!(glyphs.primary, '*');
    assert_eq!(glyphs.secondary, '*');
    assert_eq!(glyphs.empty, '.');
}

#[test]
fn one_character_is_not_enough_to_draw_a_bar_with() {
    assert!(BarGlyphs::parse("#").is_err());
}

#[test]
fn columns_can_be_dropped_and_reordered() {
    let style = ChartStyle {
        columns: vec![Column::Bar, Column::Name],
        bar_cells: 5,
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[block()], &style);
    let leader = text.lines().find(|line| line.contains("Markdown")).unwrap();

    assert!(leader.starts_with("#####"), "{text}");
    assert!(
        !text.contains('%'),
        "a dropped column leaves nothing behind\n{text}"
    );
    assert!(!text.contains("hrs"), "{text}");
}

#[test]
fn a_block_with_no_rows_says_so_rather_than_drawing_nothing() {
    let text = render_text_chart(
        &[ChartBlock::new("TOKENS BY MODEL")],
        &ChartStyle::default(),
    );

    assert!(text.contains("TOKENS BY MODEL"), "{text}");
    assert!(text.contains("nothing recorded"), "{text}");
}

#[test]
fn a_spec_reads_as_a_value_a_dimension_and_its_settings() {
    let blocks = parse_blocks("time/languages,limit=3;lines/models,title=Models").unwrap();

    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].value, ChartValue::Time);
    assert_eq!(blocks[0].rows, ChartRows::Languages);
    assert_eq!(blocks[0].limit, 3);
    assert_eq!(blocks[1].title, "Models");
}

#[test]
fn a_spec_that_names_nothing_real_is_refused_rather_than_ignored() {
    assert!(parse_blocks("time").is_err(), "a spec needs a dimension");
    assert!(parse_blocks("hours/languages").is_err(), "unknown value");
    assert!(parse_blocks("time/files").is_err(), "unknown dimension");
    assert!(parse_blocks("time/languages,limit=lots").is_err());
    assert!(parse_blocks("time/languages,depth=2").is_err());
}

#[test]
fn the_blocks_a_record_can_fill_are_folded_from_its_facts() {
    let mut day = DayBucket::new("2026-08-25");
    {
        let bucket = day.measure_mut(MEASURE_AGENT);
        bucket.seconds = 7_200;
        bucket.sessions = 2;
        bucket.languages.insert("Rust".to_owned(), 5_400);
        bucket.languages.insert("Markdown".to_owned(), 1_800);
    }
    day.add_lines("Rust", Author::Agent, "gpt-5.6", 800, 0);
    day.add_lines("Rust", Author::Human, "", 200, 0);
    day.add_lines("Markdown", Author::Agent, "claude-opus-5", 300, 0);

    let comparison = compare_activity(
        &[day],
        ActivityMeasure::default(),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-25"),
        10,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(std::slice::from_ref(&comparison), &default_blocks()),
        &ChartStyle::default(),
    );

    // Lines by default, because a line is counted where an hour is inferred.
    assert!(text.contains("LINES BY LANGUAGE"), "{text}");
    assert!(text.contains("LINES BY AUTHOR"), "{text}");
    // Eleven hundred agent lines against two hundred nobody watched an agent
    // write, said as the change they are rather than as a quantity.
    assert!(text.contains("+1,100"), "{text}");
    assert!(text.contains("LINES BY MODEL"), "{text}");
    assert!(text.contains("gpt-5.6"), "{text}");
    // The hours are there for the asking, against the same breakdown.
    let timed = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&comparison),
            &parse_blocks("lines/languages,time=on").unwrap(),
        ),
        &ChartStyle::default(),
    );
    assert!(timed.contains("1 hrs 30 mins"), "{timed}");
}

#[test]
fn a_language_block_of_lines_divides_each_bar_by_author() {
    let mut day = DayBucket::new("2026-08-25");
    day.measure_mut(MEASURE_AGENT).seconds = 3_600;
    day.add_lines("Rust", Author::Agent, "gpt-5.6", 600, 0);
    day.add_lines("Rust", Author::Human, "", 400, 0);

    let comparison = compare_activity(
        &[day],
        ActivityMeasure::default(),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-25"),
        10,
        &[],
    );
    let blocks = parse_blocks("lines/languages").unwrap();
    let text = render_text_chart(
        &build_blocks(std::slice::from_ref(&comparison), &blocks),
        &ChartStyle::default(),
    );

    // Sixty percent of a full bar in the primary glyph, the rest in the second.
    assert!(text.contains("###############=========="), "{text}");
}

#[test]
fn a_block_whose_data_was_never_recorded_stays_empty_rather_than_guessing() {
    let mut day = DayBucket::new("2026-08-25");
    day.measure_mut(MEASURE_AGENT).seconds = 3_600;
    day.add_lines("Rust", Author::Agent, "gpt-5.6", 600, 0);

    let comparison = compare_activity(
        &[day],
        ActivityMeasure::default(),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-25"),
        10,
        &[],
    );
    let blocks = parse_blocks("tokens/models").unwrap();
    let text = render_text_chart(
        &build_blocks(std::slice::from_ref(&comparison), &blocks),
        &ChartStyle::default(),
    );

    assert!(text.contains("nothing recorded"), "{text}");
}

#[test]
fn hours_no_language_can_be_put_to_are_left_out_and_declared() {
    // The terminal agents say when they were working without saying what on, and
    // they account for more of the time than the editor does. Ranking that as a
    // language would make most of the block a row that is not a language.
    let mut day = DayBucket::new("2026-08-25");
    {
        let bucket = day.measure_mut(MEASURE_AGENT);
        bucket.seconds = 10_800;
        bucket.languages.insert("Rust".to_owned(), 3_600);
    }

    let comparison = compare_activity(
        &[day],
        ActivityMeasure::default(),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-25"),
        10,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&comparison),
            &parse_blocks("time/languages").unwrap(),
        ),
        &ChartStyle::default(),
    );

    // One hour placed of three observed, and the block says so rather than
    // quietly totalling something other than what a reader of the other blocks
    // has already seen.
    let total = text.lines().find(|line| line.starts_with("Total")).unwrap();
    assert!(total.contains("1 hrs  0 mins"), "{text}");
    assert!(
        total.contains("2 hrs  0 mins not placed to a language"),
        "{text}"
    );
    assert!(text.contains("Rust"), "{text}");
    assert!(!text.contains("unknown"), "{text}");
}

#[test]
fn the_total_lines_up_with_the_figures_it_totals() {
    let text = render_text_chart(&[block()], &ChartStyle::default());
    let total = text.lines().find(|line| line.starts_with("Total")).unwrap();
    let row = text
        .lines()
        .find(|line| line.starts_with("Markdown"))
        .unwrap();

    assert_eq!(
        total.find("hrs").map(|at| at + 3),
        row.find("hrs").map(|at| at + 3),
        "the total's duration must sit above the rows' durations\n{text}"
    );
}

#[test]
fn a_long_note_on_the_total_does_not_move_the_percentages() {
    let tight = render_text_chart(&[block()], &ChartStyle::default());
    let mut wordy = block();
    wordy.summary = Some(ChartSummary::new(
        "Total",
        "91 hrs 46 mins",
        "last 30 days, 30 of 30 days, on two machines",
    ));
    let loose = render_text_chart(&[wordy], &ChartStyle::default());

    let percent_at = |text: &str| {
        text.lines()
            .find(|line| line.starts_with("Markdown"))
            .and_then(|line| line.find('%'))
    };

    assert_eq!(
        percent_at(&tight),
        percent_at(&loose),
        "a sentence on the total line is not part of the table\n{loose}"
    );
}

#[test]
fn a_blocks_total_is_the_total_of_what_it_shows() {
    let mut day = DayBucket::new("2026-08-25");
    day.measure_mut(MEASURE_AGENT).seconds = 3_600;
    day.add_lines("Rust", Author::Agent, "gpt-5.6", 900, 0);
    day.add_lines("Rust", Author::Human, "", 100, 0);

    let comparison = compare_activity(
        &[day],
        ActivityMeasure::default(),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-25"),
        10,
        &[],
    );
    let by_author = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&comparison),
            &parse_blocks("lines/authors").unwrap(),
        ),
        &ChartStyle::default(),
    );
    let by_model = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&comparison),
            &parse_blocks("lines/models").unwrap(),
        ),
        &ChartStyle::default(),
    );

    // Everyone wrote a thousand lines; the models wrote nine hundred of them. A
    // block that totalled the wrong one would make its own percentages read wrong.
    assert!(
        by_author
            .lines()
            .any(|line| line.starts_with("Total") && line.contains("1,000")),
        "{by_author}"
    );
    assert!(by_model.contains("Total"), "{by_model}");
    assert!(by_model.contains("900"), "{by_model}");
    assert!(!by_model.contains("1,000"), "{by_model}");
}

#[test]
fn minutes_line_up_even_when_one_row_has_a_single_digit() {
    let hours = ChartBlock::new("TIME BY LANGUAGE").with_rows(
        vec![
            ChartRow::new("Clojure", format_duration_aligned(5_901_180), 5_901_180),
            ChartRow::new("Go", format_duration_aligned(3_431_220), 3_431_220),
        ],
        9_332_400,
    );
    let text = render_text_chart(&[hours], &ChartStyle::default());
    let lines = text
        .lines()
        .filter(|line| line.contains("mins"))
        .collect::<Vec<_>>();

    // Seven minutes and thirteen minutes have to put their last digit in the
    // same column, which right aligning the whole phrase does not achieve.
    let digits = lines
        .iter()
        .map(|line| line.find(" mins").unwrap())
        .collect::<Vec<_>>();

    assert!(
        digits.windows(2).all(|pair| pair[0] == pair[1]),
        "the minute digits wander\n{text}"
    );
    assert!(text.contains("1,639 hrs 13 mins"), "{text}");
    assert!(text.contains("953 hrs  7 mins"), "{text}");
}

#[test]
fn a_long_duration_groups_its_hours() {
    assert_eq!(format_duration_aligned(25_703_112), "7,139 hrs 45 mins");
}

#[test]
fn a_block_reads_the_measure_it_names_rather_than_the_charts() {
    let mut day = DayBucket::new("2026-08-20");
    day.measure_mut(MEASURE_AGENT).seconds = 3_600;
    day.measure_mut(MEASURE_IMPORTED).seconds = 28_800;
    let days = vec![day];

    let fold = |measure: &str| {
        compare_activity(
            &days,
            ActivityMeasure::new(measure),
            [ActivitySpan::Days(30), ActivitySpan::All],
            None,
            12,
            &[],
        )
    };
    let folds = vec![fold(MEASURE_AGENT), fold(MEASURE_IMPORTED)];

    let specs = vec![
        BlockSpec::new(ChartValue::Time, ChartRows::Windows).of(MEASURE_AGENT),
        BlockSpec::new(ChartValue::Time, ChartRows::Windows).of(MEASURE_IMPORTED),
    ];
    let text = render_text_chart(&build_blocks(&folds, &specs), &ChartStyle::default());

    // Hours an agent spent and hours carried in from elsewhere overlap, so a
    // chart may put them side by side under names that say which is which.
    assert!(text.contains("AGENT TIME BY SPAN"), "{text}");
    assert!(text.contains("IMPORTED TIME BY SPAN"), "{text}");
    assert!(text.contains("1 hrs  0 mins"), "{text}");
    assert!(text.contains("8 hrs  0 mins"), "{text}");
}

#[test]
fn a_chart_opens_with_the_days_it_covers() {
    let mut early = DayBucket::new("2017-09-26");
    early.measure_mut(MEASURE_IMPORTED).seconds = 3_600;
    let mut late = DayBucket::new("2026-08-25");
    late.measure_mut(MEASURE_IMPORTED).seconds = 3_600;

    let text = render_text_chart(
        &build_blocks(
            &[compare_activity(
                &[early, late],
                ActivityMeasure::new(MEASURE_IMPORTED),
                [ActivitySpan::Days(30), ActivitySpan::All],
                Some("2026-08-26"),
                12,
                &[],
            )],
            &[BlockSpec::new(ChartValue::Time, ChartRows::Windows)],
        ),
        &ChartStyle::default(),
    );

    // Spelled out, and the first thing the reader meets: every figure below is a
    // share or a total of some period, and the period is not in any of them.
    assert!(
        text.starts_with("From: 26 September 2017 - To: 25 August 2026\n"),
        "{text}"
    );
}

#[test]
fn a_block_is_dated_by_what_it_counts() {
    // Durations reach back four months and line counts six weeks, which is what a
    // source that keeps one longer than the other looks like. Dating both blocks
    // by the record's outer edge would put four months under a total of lines
    // that had only ever seen six weeks of them.
    let mut early = DayBucket::new("2026-04-23");
    early.measure_mut(MEASURE_AGENT).seconds = 3_600;
    let mut late = DayBucket::new("2026-07-26");
    late.measure_mut(MEASURE_AGENT).seconds = 3_600;
    late.add_lines("Rust", Author::Agent, "a-model", 400, 0);

    let folds = [compare_activity(
        &[early, late],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(365), ActivitySpan::All],
        Some("2026-08-26"),
        12,
        &[],
    )];
    let dated = |value| {
        let text = render_text_chart(
            &build_blocks(&folds, &[BlockSpec::new(value, ChartRows::Languages)]),
            &ChartStyle::default(),
        );
        text.lines().next().unwrap_or_default().to_owned()
    };

    assert_eq!(
        dated(ChartValue::Time),
        "From: 23 April 2026 - To: 26 July 2026"
    );
    assert_eq!(
        dated(ChartValue::Lines),
        "From: 26 July 2026 - To: 26 July 2026"
    );
}

#[test]
fn a_chart_of_two_measures_covers_the_earliest_and_the_latest() {
    let mut old = DayBucket::new("2017-09-26");
    old.measure_mut(MEASURE_IMPORTED).seconds = 3_600;
    let mut new = DayBucket::new("2026-08-20");
    new.measure_mut(MEASURE_AGENT).seconds = 3_600;
    let days = vec![old, new];

    let fold = |measure: &str| {
        compare_activity(
            &days,
            ActivityMeasure::new(measure),
            [ActivitySpan::Days(30), ActivitySpan::All],
            Some("2026-08-26"),
            12,
            &[],
        )
    };
    let specs = vec![
        BlockSpec::new(ChartValue::Time, ChartRows::Windows).of(MEASURE_AGENT),
        BlockSpec::new(ChartValue::Time, ChartRows::Windows).of(MEASURE_IMPORTED),
    ];
    let text = render_text_chart(
        &build_blocks(&[fold(MEASURE_AGENT), fold(MEASURE_IMPORTED)], &specs),
        &ChartStyle::default(),
    );

    // Neither block covers this on its own: the imported hours begin in 2017 and
    // end there, the agent's are all from this month. Read together they cover
    // both ends, and stating one block's period would misdescribe the other's.
    assert!(
        text.starts_with("From: 26 September 2017 - To: 20 August 2026\n"),
        "{text}"
    );
}

#[test]
fn a_chart_asked_not_to_date_itself_does_not() {
    let style = ChartStyle {
        dates: false,
        ..ChartStyle::default()
    };
    let dated = block().covering("2026-08-01", "2026-08-26");

    assert!(
        render_text_chart(std::slice::from_ref(&dated), &style).starts_with("TIME BY LANGUAGE")
    );
    assert!(
        render_text_chart(&[dated], &ChartStyle::default()).starts_with("From: 1 August 2026 - "),
    );
}

#[test]
fn a_day_the_chart_cannot_read_is_left_unsaid() {
    // A record is a file, and a file can hold anything. A day that is not a day
    // costs the reader the line; inventing one, or refusing to draw the chart,
    // would cost more.
    let text = render_text_chart(
        &[block().covering("last tuesday", "2026-08-26")],
        &ChartStyle::default(),
    );

    assert!(text.starts_with("TIME BY LANGUAGE"), "{text}");
}

#[test]
fn a_block_naming_a_measure_nobody_folded_stays_empty() {
    let folds = vec![compare_activity(
        &[DayBucket::new("2026-08-20")],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        None,
        12,
        &[],
    )];
    let specs = vec![BlockSpec::new(ChartValue::Time, ChartRows::Windows).of("treadmill")];
    let text = render_text_chart(&build_blocks(&folds, &specs), &ChartStyle::default());

    assert!(text.contains("TREADMILL TIME BY SPAN"), "{text}");
    assert!(text.contains("nothing recorded"), "{text}");
}

#[test]
fn dropping_the_bar_does_not_drop_what_the_total_is_a_total_of() {
    let block = ChartBlock::new("TIME BY LANGUAGE")
        .with_summary(ChartSummary::new(
            "Total",
            "9 hrs",
            "last 30 days, 4 of 30 days",
        ))
        .with_rows(vec![ChartRow::new("Rust", "9 hrs", 9)], 9);
    let bare = ChartStyle {
        columns: vec![Column::Name, Column::Value],
        ..ChartStyle::default()
    };
    let text = render_text_chart(&[block], &bare);

    // The note usually rides in the bar's column; without one it has to trail
    // the row rather than vanish.
    assert!(text.contains("last 30 days, 4 of 30 days"), "{text}");
}

#[test]
fn lines_whose_language_went_unrecorded_are_named_rather_than_dropped() {
    let mut day = DayBucket::new("2026-08-20");
    day.measure_mut(MEASURE_AGENT).seconds = 3_600;
    day.add_lines("Rust", Author::Agent, "a-model", 400, 0);
    day.add_lines(UNKNOWN_LANGUAGE, Author::Agent, "a-model", 100, 0);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let specs = vec![
        BlockSpec::new(ChartValue::Lines, ChartRows::Languages),
        BlockSpec::new(ChartValue::Lines, ChartRows::Authors),
    ];
    let text = render_text_chart(
        &build_blocks(std::slice::from_ref(&fold), &specs),
        &ChartStyle::default(),
    );

    // A file without a telling extension still has lines in it. Leaving them out
    // of the per-language block would make it disagree with the block beside it.
    assert!(text.contains("unknown"), "{text}");
    let totals = text
        .lines()
        .filter(|line| line.starts_with("Total"))
        .map(|line| {
            line.split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        totals,
        vec!["+500", "+500"],
        "the two totals differ\n{text}"
    );
}

#[test]
fn a_time_block_divides_its_bars_by_who_spent_the_time() {
    let mut day = DayBucket::new("2026-08-20");
    let bucket = day.measure_mut(MEASURE_AGENT);
    bucket.seconds = 4_000;
    bucket.languages.insert("Rust".to_owned(), 4_000);
    bucket.spend("Rust", Author::Agent, "", 3_000);
    bucket.spend("Rust", Author::Human, "", 1_000);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&fold),
            &parse_blocks("time/languages,split=on").unwrap(),
        ),
        &ChartStyle {
            bar_cells: 20,
            ..ChartStyle::default()
        },
    );

    // Three quarters of the hour was an agent's and a quarter was not, by the
    // same rule that put the hour against Rust in the first place.
    assert!(text.contains("###############====="), "{text}");
    assert!(text.contains("# agent"), "{text}");
}

#[test]
fn time_from_a_source_that_names_no_author_is_drawn_in_one_piece() {
    let mut day = DayBucket::new("2026-08-20");
    let bucket = day.measure_mut(MEASURE_IMPORTED);
    bucket.seconds = 4_000;
    bucket.languages.insert("Clojure".to_owned(), 4_000);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_IMPORTED),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&fold),
            &parse_blocks("time/languages,split=on").unwrap(),
        ),
        &ChartStyle {
            bar_cells: 20,
            ..ChartStyle::default()
        },
    );

    // An imported hour is an hour nobody claimed, which is not the same as an
    // hour claimed by nobody: the bar is whole and there is no key.
    assert!(text.contains("####################"), "{text}");
    assert!(!text.contains("="), "{text}");
    assert!(!text.contains("# agent"), "{text}");
}

#[test]
fn a_block_of_hours_can_say_who_wrote_each_languages_lines() {
    let mut day = DayBucket::new("2026-08-20");
    let bucket = day.measure_mut(MEASURE_AGENT);
    bucket.seconds = 3_600;
    bucket.languages.insert("Rust".to_owned(), 3_600);
    day.add_lines("Rust", Author::Agent, "a-model", 700, 0);
    day.add_lines("Rust", Author::Human, "", 300, 0);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&fold),
            &parse_blocks("time/languages,authors=on").unwrap(),
        ),
        &ChartStyle::default(),
    );

    // The row's figure is an hour and the remark is about lines, so it says which
    // it counted: a reader of a block of hours would otherwise take the
    // percentage for a share of the hours.
    assert!(text.contains("1 hrs  0 mins"), "{text}");
    assert!(text.contains("70.00% agent lines"), "{text}");
}

#[test]
fn a_block_of_lines_says_the_share_without_naming_lines_again() {
    let mut day = DayBucket::new("2026-08-20");
    let bucket = day.measure_mut(MEASURE_AGENT);
    bucket.seconds = 3_600;
    bucket.languages.insert("Rust".to_owned(), 3_600);
    day.add_lines("Rust", Author::Agent, "a-model", 700, 0);
    day.add_lines("Rust", Author::Human, "", 300, 0);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&fold),
            &parse_blocks("lines/languages,authors=on").unwrap(),
        ),
        &ChartStyle::default(),
    );

    // Here the percentage and the figure beside it count the same thing, so the
    // remark drops the word the block heading already carries.
    assert!(text.contains("+1,000"), "{text}");
    assert!(text.contains("70.00% agent"), "{text}");
    assert!(!text.contains("agent lines"), "{text}");
}

#[test]
fn a_column_no_row_fills_is_not_drawn() {
    let mut day = DayBucket::new("2026-08-20");
    let bucket = day.measure_mut(MEASURE_AGENT);
    bucket.seconds = 3_600;
    bucket.languages.insert("Rust".to_owned(), 3_600);

    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-08-20"),
        12,
        &[],
    );
    let text = render_text_chart(
        &build_blocks(
            std::slice::from_ref(&fold),
            &parse_blocks("time/languages").unwrap(),
        ),
        &ChartStyle::default(),
    );

    // Asking for no remarks leaves no room for them: an empty column would put a
    // gutter and a run of spaces on the end of every row.
    assert!(
        text.lines().all(|line| line == line.trim_end()),
        "a line ends in spaces\n{text:?}"
    );
    assert!(!text.contains("agent lines"), "{text}");
}

#[test]
fn language_chart_dates_the_recent_window_including_removals() {
    let mut old = DayBucket::new("2026-10-01");
    old.add_lines("Rust", Author::Agent, "agent", 100, 0);
    let mut recent = DayBucket::new("2026-12-20");
    recent.add_lines("Rust", Author::Agent, "agent", 0, 3);
    let chart = |days: &[DayBucket]| {
        render_text_chart(
            &build_blocks(
                &[compare_activity(
                    days,
                    ActivityMeasure::new(MEASURE_AGENT),
                    [ActivitySpan::Days(30), ActivitySpan::All],
                    Some("2026-12-22"),
                    12,
                    &[],
                )],
                &[BlockSpec::new(ChartValue::Lines, ChartRows::Languages)],
            ),
            &ChartStyle::default(),
        )
    };
    assert!(!chart(&[old.clone()]).contains("From:"));
    let rendered = chart(&[old, recent]);
    assert!(
        rendered.starts_with("From: 20 December 2026 - To: 20 December 2026"),
        "{rendered}"
    );
    assert!(rendered.contains("-3"), "{rendered}");
}

#[test]
fn full_width_language_names_align_with_latin_names() {
    use unicode_width::UnicodeWidthStr;
    let block = ChartBlock::new("LINES BY LANGUAGE").with_rows(
        vec![
            ChartRow::new("赋", "+10", 10),
            ChartRow::new("Go", "+10", 10),
            ChartRow::new("Eliscript", "+10", 10),
        ],
        30,
    );
    let chart = render_text_chart(&[block], &ChartStyle::default());
    let columns: Vec<_> = chart
        .lines()
        .filter_map(|line| line.split_once("+10").map(|(prefix, _)| prefix.width()))
        .collect();
    assert_eq!(columns.len(), 3);
    assert!(
        columns.iter().all(|position| *position == columns[0]),
        "{chart}"
    );
}

#[test]
fn selected_languages_fold_every_other_line_into_one_row() {
    let mut day = DayBucket::new("2026-12-20");
    day.add_lines("赋", Author::Agent, "agent", 7, 3);
    day.add_lines("Eliscript", Author::Agent, "agent", 3, 1);
    day.add_lines("Rust", Author::Agent, "agent", 10, 0);
    day.add_lines("JSON", Author::Human, "", 5, 2);
    day.add_lines("Other", Author::Agent, "agent", 1, 1);
    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-12-22"),
        usize::MAX,
        &[],
    );
    let spec =
        BlockSpec::parse("lines/languages,languages=Fu|Eliscript,limit=3,authors=on").unwrap();
    let chart = render_text_chart(
        &build_blocks(std::slice::from_ref(&fold), &[spec]),
        &ChartStyle::default(),
    );
    assert!(chart.contains("+26 -7"), "{chart}");
    let rows: Vec<_> = chart
        .lines()
        .filter(|line| {
            line.starts_with("Fu") || line.starts_with("Eliscript") || line.starts_with("Other")
        })
        .collect();
    assert_eq!(rows.len(), 3, "{chart}");
    assert!(
        rows[0].starts_with("Other") && rows[0].contains("+16 -3"),
        "{chart}"
    );
    assert!(
        rows[1].starts_with("Fu") && rows[1].contains("+7 -3"),
        "{chart}"
    );
    assert!(
        rows[2].starts_with("Eliscript") && rows[2].contains("+3 -1"),
        "{chart}"
    );
    for hidden in ["赋", "Rust", "JSON"] {
        assert!(!chart.contains(hidden), "{chart}");
    }
    assert!(BlockSpec::parse("lines/languages,languages=Other").is_err());
    assert!(BlockSpec::parse("lines/models,languages=Fu").is_err());
    assert_eq!(
        BlockSpec::parse("lines/languages,languages=赋|Fu|Eliscript")
            .unwrap()
            .languages,
        ["Fu", "Eliscript"]
    );
    let mut aliased = BlockSpec::parse("lines/languages,languages=Custom|Eliscript").unwrap();
    aliased.language_aliases =
        github_personal_stats_core::custom_languages::LanguageAliases::parse(vec![
            "Fu=Custom".to_owned(),
        ])
        .unwrap();
    let chart = render_text_chart(&build_blocks(&[fold], &[aliased]), &ChartStyle::default());
    assert!(
        chart
            .lines()
            .any(|line| line.starts_with("Custom") && line.contains("+7 -3")),
        "{chart}"
    );
    assert!(
        chart
            .lines()
            .any(|line| line.starts_with("Other") && line.contains("+16 -3")),
        "{chart}"
    );
    assert!(!chart.contains("Fu"));
}

#[test]
fn the_five_largest_selected_languages_and_other_preserve_all_lines() {
    let mut day = DayBucket::new("2026-12-20");
    for (name, added) in [
        ("Rust", 20),
        ("Go", 19),
        ("Zig", 18),
        ("Python", 17),
        ("C++", 16),
        ("Java", 15),
        ("JSON", 100),
    ] {
        day.add_lines(name, Author::Agent, "agent", added, 1);
    }
    day.add_lines("Other", Author::Human, "", 5, 1);
    let fold = compare_activity(
        &[day],
        ActivityMeasure::new(MEASURE_AGENT),
        [ActivitySpan::Days(30), ActivitySpan::All],
        Some("2026-12-22"),
        usize::MAX,
        &[],
    );
    let spec = BlockSpec::parse(
        "lines/languages,languages=Java|Python|C++|Zig|Go|Rust,limit=6,authors=on",
    )
    .unwrap();
    let chart = render_text_chart(&build_blocks(&[fold], &[spec]), &ChartStyle::default());
    assert!(chart.contains("+210 -8"), "{chart}");
    assert!(
        chart.lines().any(|line| line.starts_with("Other")
            && line.contains("+120 -3")
            && line.contains("95.12%")),
        "{chart}"
    );
    let rows: Vec<_> = chart
        .lines()
        .filter(|line| {
            ["Other", "Rust", "Go", "Zig", "Python", "C++"]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .collect();
    assert_eq!(rows.len(), 6, "{chart}");
    for (row, name) in rows
        .iter()
        .zip(["Other", "Rust", "Go", "Zig", "Python", "C++"])
    {
        assert!(row.starts_with(name), "{chart}");
    }
    assert!(
        !chart.contains("Java") && !chart.contains("JSON"),
        "{chart}"
    );
}
