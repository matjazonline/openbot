use std::fmt::Write;

use uuid::Uuid;

use crate::application::meetings::{
    browse::{MeetingDestination, MeetingPagePosition, MeetingPanel, MeetingRow},
    transcript::{CanonicalTranscript, TranscriptSummary},
};

use super::{escape_html_attr, escape_html_text};

fn scope(company: Uuid, channel: Option<Uuid>) -> String {
    channel.map_or_else(
        || format!("company_id={company}"),
        |channel| format!("company_id={company}&channel_id={channel}"),
    )
}

pub(crate) fn launcher(company: Uuid, channel: Option<Uuid>) -> String {
    let query = escape_html_attr(&scope(company, channel));
    format!(
        r#"<details class="border-b border-base-300 px-4 py-2">
        <summary class="cursor-pointer text-sm font-medium"
            hx-get="/ui/meetings/workspace?{query}" hx-trigger="click once"
            hx-target="next [data-mailbox-meetings]" hx-swap="innerHTML">Meetings</summary>
        <div data-mailbox-meetings class="max-h-[55vh] overflow-y-auto py-2">
            <a class="link text-sm" href="/ui/meetings?{query}">Open meetings workspace</a>
        </div>
    </details>"#
    )
}

pub(crate) fn workspace(
    company: Uuid,
    channel: Option<Uuid>,
    after: Option<MeetingPagePosition>,
    view: &MeetingPanel,
) -> String {
    let query = escape_html_attr(&scope(company, channel));
    let content = panel(company, channel, after, view);
    format!(
        r#"<script defer src="/assets/meetings.js"></script>
       <main class="mx-auto max-w-4xl space-y-6 p-4 sm:p-8">
         <nav class="text-sm"><a class="link" href="/ui?{query}">Mailbox</a></nav>
         {content}
       </main>"#
    )
}

pub(crate) fn panel(
    company: Uuid,
    channel: Option<Uuid>,
    after: Option<MeetingPagePosition>,
    view: &MeetingPanel,
) -> String {
    let query = escape_html_attr(&scope(company, channel));
    let mut controls = String::new();
    if view.controls.record {
        let _ = write!(
            controls,
            r#"<a class="btn btn-primary" href="/ui/meetings/recorder?{query}">Record in person</a>"#
        );
    }
    let join = if view.controls.remote {
        let visibility = visibility(channel);
        format!(
            r#"
        <details class="collapse collapse-arrow border border-base-300 bg-base-100">
          <summary class="collapse-title font-semibold">Join meeting</summary>
          <div class="collapse-content">
            <form class="grid gap-3" data-meeting-create data-company="{company}">
              <label class="grid gap-1"><span>Meeting title</span><input class="input w-full" name="title" maxlength="512" required></label>
              <label class="grid gap-1"><span>Meeting link</span><input class="input w-full" name="join_url" type="url" required placeholder="https://"></label>
              {visibility}
              <label class="flex items-start gap-2"><input class="checkbox" name="consent" type="checkbox" required autocomplete="off">
                <span>Everyone has been told about the recording and agreed to it.</span></label>
              <button class="btn btn-primary w-fit" type="submit">Join meeting</button>
              <p role="status" data-meeting-status class="text-sm"></p>
            </form>
          </div>
        </details>"#
        )
    } else {
        String::new()
    };
    let calendar = if view.controls.remote {
        let visibility = visibility(channel);
        format!(
            r#"<details class="collapse collapse-arrow border border-base-300 bg-base-100" data-meeting-calendar data-company="{company}">
           <summary class="collapse-title font-semibold">Calendar Auto-Join</summary>
           <div class="collapse-content">
             <form class="grid gap-3">
               <label class="grid gap-1"><span>Connected calendar</span>
                 <select class="select w-full" name="account" required><option value="">Choose an account</option></select>
               </label>
               <button class="btn btn-outline w-fit" type="button" data-calendar-load>Show upcoming meetings</button>
               <fieldset data-calendar-events class="grid gap-2" disabled>
                 <legend class="font-medium">Upcoming meetings</legend>
                 <p>Choose an account to see upcoming meetings.</p>
               </fieldset>
               {visibility}
               <label class="flex items-start gap-2"><input class="checkbox" name="consent" type="checkbox" autocomplete="off">
                 <span>I confirm recording consent for the meetings I select.</span></label>
               <div class="flex flex-wrap gap-2"><button class="btn btn-primary" type="submit" disabled>Save Auto-Join</button>
               <button class="btn btn-ghost" type="button" data-calendar-revoke hidden>Turn off Auto-Join</button></div>
               <p class="text-sm" role="status" data-meeting-status></p>
             </form>
           </div>
        </details>"#
        )
    } else {
        String::new()
    };
    let page_query = escape_html_attr(&page_scope(company, channel, after));
    let list = rows(company, channel, view);
    format!(
        r#"<div class="space-y-4" data-meeting-workspace>
      <header class="flex flex-wrap items-end justify-between gap-4 border-b border-base-300 pb-4">
        <h1 class="text-3xl font-semibold">Meetings</h1>{controls}
      </header>
      {join}{calendar}
      <section aria-labelledby="meeting-schedule-heading" data-meeting-stream="/ui/meetings/events?{page_query}">
        <h2 id="meeting-schedule-heading" class="mb-3 text-lg font-semibold">Upcoming &amp; live calls</h2>
        <div data-meeting-list data-source="/ui/meetings/panel?{page_query}">{list}</div>
      </section>
    </div>"#
    )
}

pub(crate) fn rows(company: Uuid, channel: Option<Uuid>, view: &MeetingPanel) -> String {
    let mut rows = String::new();
    let mut completed = String::new();
    for row in &view.rows {
        let title = escape_html_text(&row.title);
        let id = row.id;
        let status = status_label(&row.status);
        let controls = if row.can_control
            && matches!(
                row.status.as_str(),
                "scheduled" | "dispatching" | "waiting_room" | "in_call" | "recording"
            ) {
            let (action, label) = if row.source == "in_person" || row.status == "scheduled" {
                (
                    if row.source == "in_person" {
                        "cancel"
                    } else {
                        "leave"
                    },
                    "Cancel",
                )
            } else {
                ("leave", "Leave meeting")
            };
            format!(
                r#"<button type="button" class="btn btn-ghost btn-sm" data-meeting-action="{action}" data-company="{company}" data-meeting="{id}">{label}</button>"#
            )
        } else {
            String::new()
        };
        let time = row
            .scheduled_start_at
            .filter(|_| row.status == "scheduled")
            .map_or_else(
                || {
                    row.active_since
                        .filter(|_| matches!(row.status.as_str(), "in_call" | "recording"))
                        .map_or_else(String::new, |at| {
                            format!(r#"<time data-meeting-since="{}"></time>"#, at.to_rfc3339())
                        })
                },
                |at| {
                    format!(
                        r#"<time datetime="{}">{} UTC</time>"#,
                        at.to_rfc3339(),
                        at.format("%b %d, %H:%M")
                    )
                },
            );
        let region = if matches!(
            row.status.as_str(),
            "completed" | "cancelled" | "failed" | "denied_permission"
        ) {
            &mut completed
        } else {
            &mut rows
        };
        let _ = write!(
            region,
            r#"
          <li class="flex flex-wrap items-center justify-between gap-3 border-base-300 p-3 sm:p-4">
            <div class="min-w-0"><a class="link link-hover break-words font-medium" href="/ui/meetings/{id}?company_id={company}">{title}</a>
              <p class="text-sm text-base-content/70">{status} {time}</p></div>
            {controls}
            <p class="basis-full text-sm" role="status" data-meeting-status hidden></p>
          </li>"#
        );
    }
    if rows.is_empty() {
        rows.push_str(
            r#"<li class="p-4 text-sm text-base-content/70">No upcoming or live calls.</li>"#,
        );
    }
    let mut html = format!(
        r#"<ul class="divide-y divide-base-300 border border-base-300 bg-base-100">{rows}</ul>"#
    );
    if !completed.is_empty() {
        let _ = write!(
            html,
            r#"<h3 class="mt-6 mb-2 font-semibold">Past meetings</h3><ul class="divide-y divide-base-300 border border-base-300 bg-base-100">{completed}</ul>"#
        );
    }
    if view.more
        && let Some(last) = view.rows.last()
    {
        let query = escape_html_attr(&page_scope(
            company,
            channel,
            Some(MeetingPagePosition {
                updated_at: last.updated_at,
                id: last.id,
            }),
        ));
        let _ = write!(
            html,
            r#"<a class="btn btn-ghost mt-3" href="/ui/meetings?{query}">Older meetings</a>"#
        );
    }
    html
}

fn page_scope(company: Uuid, channel: Option<Uuid>, after: Option<MeetingPagePosition>) -> String {
    let query = scope(company, channel);
    match after {
        Some(after) => {
            url::form_urlencoded::Serializer::for_suffix(format!("{query}&"), query.len() + 1)
                .append_pair("after_time", &after.updated_at.to_rfc3339())
                .append_pair("after_id", &after.id.to_string())
                .finish()
        }
        None => query,
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "scheduled" => "Scheduled",
        "dispatching" => "Joining",
        "waiting_room" => "Waiting room — admit bot",
        "in_call" => "In call",
        "recording" => "Recording",
        "transcribing" => "Transcribing",
        "completed" => "Completed",
        "cancelled" => "Cancelled",
        "denied_permission" => "Recording permission denied",
        _ => "Failed",
    }
}

fn visibility(channel: Option<Uuid>) -> String {
    let option = channel.map_or_else(String::new, |channel| {
        format!(r#"<option value="{channel}">Share with this Desk or Room</option>"#)
    });
    format!(
        r#"<label class="grid gap-1"><span>Visibility</span><select name="target" class="select w-full" autocomplete="off">
         <option value="">Private to me</option>{option}</select></label>"#
    )
}

pub(crate) fn recorder(company: Uuid, channel: Option<Uuid>, file: bool) -> String {
    let visibility = visibility(channel);
    let alternative = if file {
        r#"<label class="grid gap-1" data-meeting-file><span>Upload a file instead</span>
            <input class="file-input w-full" name="file" type="file" accept="audio/webm,audio/mp4,audio/mpeg,audio/wav,audio/ogg,audio/flac"></label>"#
    } else {
        ""
    };
    format!(
        r#"<script defer src="/assets/meetings.js"></script>
    <main class="mx-auto max-w-xl space-y-5 p-4 sm:p-8">
      <a class="link text-sm" href="/ui/meetings?company_id={company}">Meetings</a>
      <h1 class="text-3xl font-semibold">Record a meeting</h1>
      <div class="border border-base-300 bg-base-200 p-4" aria-live="polite">
        <p data-meeting-indicator class="font-semibold">Microphone off</p>
        <p data-meeting-clock class="text-sm tabular-nums"></p>
        <progress class="progress progress-primary mt-2" max="1" value="0" data-meeting-progress aria-label="Audio upload progress"></progress>
      </div>
      <form class="grid gap-4" data-meeting-recorder data-company="{company}" data-chunk-size="{}" data-byte-limit="{}" data-chunk-limit="{}">
        <label class="grid gap-1"><span>Meeting title</span><input class="input w-full" name="title" maxlength="512" required></label>
        {visibility}
        <label class="flex items-start gap-2"><input class="checkbox" name="consent" type="checkbox" required autocomplete="off">
          <span>Everyone present has been told and has agreed to recording. OpenBots records your confirmation.</span></label>
        {alternative}
        <div class="flex flex-wrap gap-2">
          <button class="btn btn-primary" type="submit" data-meeting-start>Start recording</button>
          <button class="btn btn-error" type="button" data-meeting-stop hidden>Stop</button>
          <button class="btn btn-ghost" type="button" data-meeting-cancel hidden>Cancel</button>
        </div>
        <p role="status" data-meeting-status class="text-sm"></p>
      </form>
    </main>"#,
        crate::application::meetings::in_person::CHUNK_BYTES,
        crate::application::meetings::ports::STT_AUDIO_LIMIT,
        crate::application::meetings::in_person::CHUNK_COUNT
    )
}

pub(crate) fn detail(
    company: Uuid,
    row: &MeetingRow,
    transcript: Option<&CanonicalTranscript>,
    destinations: &[MeetingDestination],
    query: &str,
    page: usize,
) -> String {
    let title = escape_html_text(&row.title);
    let source = if row.source == "in_person" {
        "In-person recording"
    } else {
        "Remote meeting"
    };
    let id = row.id;
    let mut actions = String::new();
    if row.can_recover_audio {
        let _ = write!(
            actions,
            r#"<a class="btn btn-outline" href="/ui/meetings/{id}/download/audio?company_id={company}">Download audio</a>"#
        );
    }
    if transcript.is_some() {
        let _ = write!(
            actions,
            r#"<a class="btn btn-outline" href="/ui/meetings/{id}/download/markdown?company_id={company}">Download Markdown</a>
          <a class="btn btn-outline" href="/ui/meetings/{id}/download/json?company_id={company}">Download JSON</a>"#
        );
        if let (Some(channel), Some(thread)) = (row.channel_id, row.thread_id) {
            let _ = write!(
                actions,
                r#"<a class="btn btn-primary" href="/ui?company_id={company}&amp;channel_id={channel}&amp;thread_id={thread}">Ask agent about this call</a>"#
            );
        }
    }
    if row.can_delete {
        let _ = write!(
            actions,
            r#"<details class="rounded-box border border-error/30 p-2">
              <summary class="cursor-pointer text-sm font-medium text-error">Delete meeting</summary>
              <p class="my-2 max-w-md text-sm">Deletion removes meeting content OpenBots controls. Downloads and delivered mail may still exist. Providers may retain data under their own policies.</p>
              <button class="btn btn-error btn-sm" type="button" data-meeting-action="delete" data-company="{company}" data-meeting="{id}">Confirm deletion</button>
              <p class="mt-2 text-sm" role="status" data-meeting-status hidden></p>
            </details>"#
        );
    }
    let share = share_form(company, row, destinations);
    let content = transcript.map_or_else(String::new, |transcript| {
        transcript_turns(company, row.id, transcript, query, page)
    });
    let pending = if row.visibility == "channel_shared"
        && row.status == "completed"
        && row.thread_id.is_none()
    {
        r#"<p role="status">Publication pending</p>"#
    } else {
        ""
    };
    let status = status_label(&row.status);
    format!(
        r#"<script defer src="/assets/meetings.js"></script>
      <main class="mx-auto max-w-4xl space-y-6 p-4 sm:p-8">
        <nav class="text-sm"><a class="link" href="/ui/meetings?company_id={company}">Meetings</a></nav>
        <header class="space-y-2 border-b border-base-300 pb-4">
          <p class="text-sm text-base-content/70">{source} · {status}</p>
          <h1 class="break-words text-3xl font-semibold">{title}</h1>
          {pending}
        </header>
        <div class="flex flex-wrap gap-2">{actions}<p class="basis-full text-sm" role="status" data-meeting-status hidden></p></div>
        {share}{content}
      </main>"#
    )
}

fn share_form(company: Uuid, row: &MeetingRow, destinations: &[MeetingDestination]) -> String {
    if destinations.is_empty() {
        return String::new();
    }
    let mut options = String::new();
    for target in destinations {
        let name = escape_html_text(&target.name);
        let kind = if target.kind == "room" {
            "Room"
        } else {
            "Desk"
        };
        let _ = write!(
            options,
            r#"<option value="{}">{kind} · {name}</option>"#,
            target.id
        );
    }
    format!(
        r#"<form class="grid gap-3 border border-base-300 bg-base-100 p-4 sm:grid-cols-[1fr_auto] sm:items-end"
          data-meeting-share data-company="{company}" data-meeting="{}" data-level="{}">
          <label class="grid gap-1"><span>Share transcript with Desk or Room</span>
            <select class="select w-full" name="target" required autocomplete="off">
              <option value="">Choose a destination</option>{options}
            </select></label>
          <button type="submit" class="btn btn-primary">Share transcript</button>
          <p role="status" data-meeting-status class="text-sm"></p>
      </form>"#,
        row.id, row.access_level
    )
}

fn transcript_turns(
    company: Uuid,
    meeting: Uuid,
    transcript: &CanonicalTranscript,
    query: &str,
    page: usize,
) -> String {
    const PAGE: usize = 75;
    let query: String = query.chars().take(200).collect();
    let filter = query.to_lowercase();
    let mut results = transcript
        .segments
        .iter()
        .filter_map(|turn| {
            let speaker = transcript
                .summary
                .speakers
                .get(turn.speaker_label)
                .map(TranscriptSummary::speaker_name)?;
            (filter.is_empty()
                || speaker.to_lowercase().contains(&filter)
                || turn.text.to_lowercase().contains(&filter))
            .then_some((turn, speaker))
        })
        .skip(page.saturating_mul(PAGE))
        .peekable();
    let speaker_column = transcript.summary.speakers.iter().any(|speaker| {
        matches!(
            speaker,
            crate::application::meetings::ports::TranscriptSpeakerLabel::Observed { .. }
        )
    });
    let mut turns = String::new();
    for (turn, speaker) in results.by_ref().take(PAGE) {
        let timestamp = turn.start_ms.map_or_else(
            || "—".into(),
            |ms| {
                format!(
                    "{:02}:{:02}:{:02}",
                    ms / 3_600_000,
                    ms / 60_000 % 60,
                    ms / 1000 % 60
                )
            },
        );
        let speaker = if speaker_column {
            format!(
                "<span class=\"font-medium\">{}</span>",
                escape_html_text(speaker)
            )
        } else {
            String::new()
        };
        let text = escape_html_text(&turn.text);
        let _ = write!(
            turns,
            r#"<li class="grid gap-1 p-3 sm:grid-cols-[6rem_1fr]" data-transcript-turn>
            <span class="text-sm text-base-content/70 tabular-nums">{timestamp}</span>
            <div>{speaker}<p class="whitespace-pre-wrap break-words">{text}</p></div></li>"#
        );
    }
    let mut paging = String::new();
    for (target, label) in [
        (page.checked_sub(1), "Previous"),
        (results.peek().map(|_| page.saturating_add(1)), "Next"),
    ] {
        if let Some(target) = target {
            let link = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("company_id", &company.to_string())
                .append_pair("search", &query)
                .append_pair("page", &target.to_string())
                .finish();
            let _ = write!(
                paging,
                r#"<a class="btn btn-ghost btn-sm" href="/ui/meetings/{meeting}?{}">{label}</a>"#,
                escape_html_attr(&link)
            );
        }
    }
    let speakers = if speaker_column {
        ""
    } else {
        "<p class=\"text-sm text-base-content/70\">Speakers were not separated.</p>"
    };
    if turns.is_empty() {
        turns.push_str("<li class=\"p-3 text-sm\">No matching turns.</li>");
    }
    format!(
        r#"<section class="space-y-3" aria-labelledby="transcript-heading">
      <h2 id="transcript-heading" class="text-xl font-semibold">Transcript</h2>{speakers}
      <form class="flex flex-wrap items-end gap-2" data-transcript-search>
        <input type="hidden" name="company_id" value="{company}">
        <label class="grid flex-1 gap-1"><span>Search transcript</span>
          <input type="search" class="input w-full" name="search" maxlength="200" value="{}"></label>
        <button class="btn btn-outline" type="submit">Search all turns</button>
      </form>
      <ol class="divide-y divide-base-300 border border-base-300 bg-base-100">{turns}</ol>
      <nav class="flex gap-2" aria-label="Transcript pages">{paging}</nav>
    </section>"#,
        escape_html_attr(&query)
    )
}
