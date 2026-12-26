use super::*;

impl Report {
    pub fn svg(&self, sort: &str, limit: usize, dark: bool) -> Result<String, &'static str> {
        let (bg, fg, muted, ink, track) = if dark {
            ("#101b25", "#edf5fa", "#a6becb", "#58deba", "#243746")
        } else {
            ("#fbfaf5", "#162f30", "#516968", "#087956", "#e3ebe7")
        };
        let mut rows = self.repositories.iter().collect::<Vec<_>>();
        let metric: fn(&Project) -> u64 = match sort {
            "stars" => |p| p.stars,
            "commits" => |p| p.commits,
            "merged" => |p| p.merged_prs,
            "reviews" => |p| p.reviewed_prs,
            "issues" => |p| p.issues,
            "months" => |p| p.active_months as u64,
            _ => return Err("invalid contribution sort"),
        };
        if !(1..=100).contains(&limit) {
            return Err("limit must be 1..100");
        }
        rows.sort_by_key(|p| std::cmp::Reverse(metric(p)));
        let total = rows.len();
        rows.truncate(limit);
        let max = rows.first().map(|p| metric(p)).unwrap_or(0).max(1);
        let h = 142 + rows.len().max(1) * 54;
        let note = if self.partial { " · PARTIAL" } else { "" };
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 920 {h}" width="920" height="{h}" role="img" aria-label="Contribution report for {}"><rect width="100%" height="100%" rx="18" fill="{bg}"/><g font-family="system-ui,sans-serif" fill="{fg}"><text x="28" y="42" font-size="23" font-weight="700">{} / {}</text><text x="892" y="40" fill="{ink}" font-size="14" text-anchor="end">CONTRIBUTIONS{note}</text><g font-size="13" fill="{muted}"><text x="28" y="82">PROJECT  ·  {sort}</text>"#,
            self.account, self.account, self.year
        );
        for (i, label) in ["Stars", "Commits", "Merged", "Reviews", "Issues", "Months"]
            .iter()
            .enumerate()
        {
            let x = 456 + i * 87;
            svg.push_str(&format!(
                r#"<text x="{x}" y="82" text-anchor="end">{label}</text>"#
            ));
        }
        svg.push_str("</g>");
        if total == 0 {
            svg.push_str(r#"<text x="28" y="131">No visible contributions</text>"#)
        }
        for (i, p) in rows.iter().enumerate() {
            let y = 96 + 54 * i;
            let width = 334.0 * metric(p) as f64 / max as f64;
            let name = if p.name.len() > 37 {
                format!("{}…", &p.name[..36])
            } else {
                p.name.clone()
            };
            svg.push_str(&format!(r#"<g transform="translate(28 {y})"><text y="21" font-size="16" font-weight="600">{name}</text><rect y="32" width="334" height="4" rx="2" fill="{track}"/><rect y="32" width="{width:.1}" height="4" rx="2" fill="{ink}"/>"#));
            for (j, value) in [
                p.stars,
                p.commits,
                p.merged_prs,
                p.reviewed_prs,
                p.issues,
                p.active_months as u64,
            ]
            .iter()
            .enumerate()
            {
                let x = 428 + j * 87;
                let text = if j == 0 && p.visibility == "private" {
                    "–".into()
                } else {
                    value.to_string()
                };
                svg.push_str(&format!(
                    r#"<text x="{x}" y="26" font-size="16" text-anchor="end">{text}</text>"#
                ));
            }
            svg.push_str("</g>");
        }
        svg.push_str(&format!(r#"<text x="28" y="{}" fill="{muted}" font-size="13">Showing {} of {total} rows · UTC · ordered by {sort}</text></g></svg>"#,h-19,rows.len()));
        Ok(svg)
    }
}
