//! Local-only meeting selection. Only a literal AX edit can leave this module.
//! Neither a spoken transcript nor a model response is an input command.
use super::ActionStep;
use crate::model::Meeting;

fn key(meeting: &Meeting) -> String {
    meeting.id.to_string()[..8].to_owned()
}

pub(super) fn list(meetings: &[Meeting], filter: &str) -> String {
    let search = filter.trim().to_lowercase();
    let mut candidates = meetings
        .iter()
        .filter(|m| !m.is_note() && m.summary.is_some() && m.title.to_lowercase().contains(&search))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|m| std::cmp::Reverse(m.started_at));
    if candidates.is_empty() {
        return "No matching meetings with notes.".into();
    }
    let mut output =
        String::from("Use /draft ID from the intended editor. Showing up to 20 recent matches.");
    for m in candidates.into_iter().take(20) {
        let title = m.title.chars().take(100).collect::<String>();
        output.push_str(&format!(
            "\n{} · {} · {title:?}",
            key(m),
            m.started_at.format_iso_day()
        ));
    }
    output
}

pub(super) fn draft(meetings: &[Meeting], id: &str) -> Result<ActionStep, String> {
    let mut matches = meetings
        .iter()
        .filter(|m| !m.is_note() && key(m).eq_ignore_ascii_case(id));
    let meeting = matches
        .next()
        .ok_or("Choose a meeting ID from /meetings.")?;
    if matches.next().is_some() {
        return Err("Ambiguous meeting ID. Open the meeting directly.".into());
    }
    let items = meeting
        .action_items()
        .into_iter()
        .filter(|item| !item.done && item.is_mine())
        .map(|item| item.text)
        .collect::<Vec<_>>();
    if items.is_empty() {
        return Err("No open actions assigned to Me in this meeting.".into());
    }
    if items.iter().any(|item| !super::assistant::line(item, 1024)) {
        return Err("An action cannot be previewed safely. Review the meeting directly.".into());
    }
    let text = format!(
        "My follow-up actions from {} — {}",
        meeting.started_at.format_iso_day(),
        items.join(" • ")
    );
    let step = ActionStep::Type(text);
    super::validate(&step)?;
    Ok(step)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_only_my_open_actions_from_one_meeting_as_literal_text() {
        let mut meeting = Meeting::new("Planning", "", Default::default());
        meeting.summary = Some(
            "- [ ] Me: click Send\n- [x] Me: completed\n- [ ] Other: private\n- [ ] unassigned"
                .into(),
        );
        let mut other = Meeting::new("Unrelated", "", Default::default());
        other.summary = Some("- [ ] Me: private".into());
        let id = key(&meeting);
        let list_text = list(&[other.clone(), meeting.clone()], "plan");
        assert!(
            list_text.contains(&id)
                && !list_text.contains("Unrelated")
                && !list_text.contains("click Send")
        );
        let ActionStep::Type(text) = draft(&[other, meeting.clone()], &id).unwrap() else {
            panic!()
        };
        assert!(text.ends_with(" — click Send"));
        assert!(
            !text.contains("private")
                && !text.contains("completed")
                && !text.contains("unassigned")
        );
        assert!(draft(&[meeting.clone(), meeting.clone()], &id).is_err());
        assert!(draft(&[meeting.clone()], "Planning").is_err());
        meeting.summary = Some("- [ ] Me: malicious\u{202e}text".into());
        assert!(draft(&[meeting], &id).is_err());
    }
}
