//! Reusable Chat Transport Kit primitives (application layer).
//!
//! Pure domain/application logic for deterministic markdown chunking, per-installation/conversation
//! token-bucket + `Retry-After` pacing, ambiguous-outcome reconciliation, and interactive callback
//! routing. Imports zero adapter, HTTP, SQL, or provider SDK crates.

pub mod delivery;
pub mod identity_link;
pub mod interactivity;
pub mod reconcile_worker;

pub use delivery::{
    ChatDeliveryEngine, ChatDeliveryReconciler, ChatEgressClient, ChatRateLimiter,
    ChatReconcileOutcome, ChatReconcileQueue, ChatReconcileSettlement, ClaimedUnknownPart,
    CustomerCareWindowStore, DeliveryStatusReceiptStore, MAX_PACING_SCOPES, MAX_RECONCILE_PROBES,
    MAX_RETRY_AFTER, MIN_RETRY_AFTER, PacingScope, ProviderDeliveryStatus, ProviderStatusReceipt,
    ReconcileAuthority, StatusReceiptOutcome, TokenBucketPolicy, UnknownPartProber,
};
pub use interactivity::{
    InteractiveCallbackExecution, InteractiveCallbackOutcome, InteractiveCallbackRouter,
    InteractiveCallbackStore, InteractiveHintResponder, InteractivePromptDeliveryStore,
    NewInteractivePromptDelivery, UNLINKED_ACTOR_APPROVAL_HINT,
};
pub use reconcile_worker::ChatReconcileWorker;

use crate::transport::{ContentDigest, MAX_DELIVERY_PARTS, PartKey};

/// Deterministic message chunking bounds for a chat transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatChunkPolicy {
    pub max_chars: usize,
    pub max_parts: usize,
}

impl ChatChunkPolicy {
    pub const SLACK: Self = Self::new(3_500, MAX_DELIVERY_PARTS);
    pub const MICROSOFT_TEAMS: Self = Self::new(20_000, MAX_DELIVERY_PARTS);
    pub const WHATSAPP: Self = Self::new(4_000, MAX_DELIVERY_PARTS);

    /// Constructs a policy bounded by [`MAX_DELIVERY_PARTS`].
    pub const fn new(max_chars: usize, max_parts: usize) -> Self {
        let capped_parts = if max_parts > MAX_DELIVERY_PARTS {
            MAX_DELIVERY_PARTS
        } else {
            max_parts
        };
        Self {
            max_chars,
            max_parts: capped_parts,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChatChunkError {
    #[error("cannot chunk an empty chat message")]
    EmptyMessage,
    #[error("invalid chunk policy: max_chars={max_chars}, max_parts={max_parts}")]
    InvalidPolicy { max_chars: usize, max_parts: usize },
    #[error("message requires more than {max_parts} parts under {max_chars}-char limit")]
    TooManyParts { max_chars: usize, max_parts: usize },
}

/// Stable part key for chunk `index`, surviving worker restarts and re-renders.
pub fn part_key_for_index(index: usize) -> PartKey {
    PartKey::parse(format!("part:{index}")).expect("chunk part key fits within MAX_PART_KEY_BYTES")
}

/// Stable non-secret content digest for reconciliation matching of one rendered chunk.
pub fn part_digest_for_chunk(chunk: &str) -> ContentDigest {
    ContentDigest::sha256_of(chunk.as_bytes())
}

/// Splits markdown text deterministically into ordered chunks within `policy.max_chars`,
/// respecting UTF-8 boundaries, natural breaks, and triple-backtick code fences.
///
/// If a split occurs inside a fenced code block (```` ```lang ````), the current chunk closes the
/// fence with `\n``` ` and the next chunk reopens it with ```` ```lang\n ```` so every chunk is
/// self-contained valid markdown.
pub fn chunk_markdown_message(
    text: &str,
    policy: ChatChunkPolicy,
) -> Result<Vec<String>, ChatChunkError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ChatChunkError::EmptyMessage);
    }
    if policy.max_chars < 32 || policy.max_parts == 0 || policy.max_parts > MAX_DELIVERY_PARTS {
        return Err(ChatChunkError::InvalidPolicy {
            max_chars: policy.max_chars,
            max_parts: policy.max_parts,
        });
    }

    if trimmed.chars().count() <= policy.max_chars {
        return Ok(vec![trimmed.to_string()]);
    }

    let mut chunks = Vec::new();
    let mut remaining = trimmed;
    let mut open_fence: Option<String> = None;

    while !remaining.is_empty() {
        if chunks.len() >= policy.max_parts {
            return Err(ChatChunkError::TooManyParts {
                max_chars: policy.max_chars,
                max_parts: policy.max_parts,
            });
        }

        let prefix = match &open_fence {
            Some(fence_header) => format!("{fence_header}\n"),
            None => String::new(),
        };
        let prefix_chars = prefix.chars().count();
        // Reserve room for a closing "\n```" fence in case this chunk ends inside a code block.
        let close_reserve = 4usize;
        if prefix_chars + close_reserve >= policy.max_chars {
            return Err(ChatChunkError::InvalidPolicy {
                max_chars: policy.max_chars,
                max_parts: policy.max_parts,
            });
        }

        let rem_chars = remaining.chars().count();
        if prefix_chars + rem_chars <= policy.max_chars {
            let chunk = format!("{prefix}{remaining}");
            chunks.push(chunk);
            break;
        }

        // First compute the candidate slice that leaves room for a potential closing fence.
        let budget = policy.max_chars - prefix_chars - close_reserve;
        let split_byte = choose_split_byte(remaining, budget);
        let raw_slice = &remaining[..split_byte];
        let next_open_fence = track_fence_state(open_fence.as_deref(), raw_slice, policy.max_chars);

        let mut chunk = String::with_capacity(prefix.len() + raw_slice.len() + 4);
        chunk.push_str(&prefix);
        chunk.push_str(raw_slice.trim_end_matches('\n'));
        if next_open_fence.is_some() {
            chunk.push_str("\n```");
        }
        chunks.push(chunk);

        open_fence = next_open_fence;
        remaining = remaining[split_byte..].trim_start_matches('\n');
    }

    Ok(chunks)
}

fn choose_split_byte(text: &str, max_chars: usize) -> usize {
    let mut limit_byte = text.len();
    for (count, (idx, _)) in text.char_indices().enumerate() {
        if count == max_chars {
            limit_byte = idx;
            break;
        }
    }
    let window = &text[..limit_byte];
    // Prefer paragraph break, then line break, then whitespace, then hard UTF-8 char boundary.
    if let Some(pos) = window.rfind("\n\n")
        && pos > 0
    {
        return pos + 2;
    }
    if let Some(pos) = window.rfind('\n')
        && pos > 0
    {
        return pos + 1;
    }
    if let Some(pos) = window.rfind(' ')
        && pos > 0
    {
        return pos + 1;
    }
    limit_byte
}

fn track_fence_state(initial: Option<&str>, slice: &str, max_chars: usize) -> Option<String> {
    let max_header_chars = max_chars.saturating_sub(12).clamp(3, 24);
    let mut state = initial.map(ToOwned::to_owned);
    for line in slice.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            if state.is_some() {
                state = None;
            } else {
                // Keep fence header bounded relative to `max_chars` so reopening never overflows.
                let header: String = trimmed.chars().take(max_header_chars).collect();
                state = Some(header);
            }
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_kit_delivery_chunking_preserves_code_fences_and_determinism() {
        let markdown = concat!(
            "Intro paragraph.\n\n",
            "```rust\n",
            "fn one() { println!(\"line one\"); }\n",
            "fn two() { println!(\"line two\"); }\n",
            "fn three() { println!(\"line three\"); }\n",
            "```\n\n",
            "Outro line."
        );
        let policy = ChatChunkPolicy::new(72, 10);
        let first = chunk_markdown_message(markdown, policy).unwrap();
        let second = chunk_markdown_message(markdown, policy).unwrap();
        assert_eq!(first, second, "chunking must be deterministic");
        assert!(first.len() >= 2, "expected multiple chunks: {first:?}");
        for (idx, chunk) in first.iter().enumerate() {
            assert!(
                chunk.chars().count() <= policy.max_chars,
                "chunk {idx} exceeded max_chars: {} > {} ({chunk:?})",
                chunk.chars().count(),
                policy.max_chars
            );
            let fence_count = chunk
                .lines()
                .filter(|line| line.trim_start().starts_with("```"))
                .count();
            assert_eq!(
                fence_count % 2,
                0,
                "chunk {idx} has unbalanced code fences: {chunk:?}"
            );
            assert_eq!(
                part_key_for_index(idx).as_str(),
                format!("part:{idx}"),
                "part key must stay stable across restarts"
            );
            assert_eq!(
                part_digest_for_chunk(chunk),
                part_digest_for_chunk(&second[idx])
            );
        }
    }

    #[test]
    fn chat_kit_delivery_chunking_respects_utf8_and_max_parts() {
        let emoji_msg = "🚀".repeat(90);
        let chunks = chunk_markdown_message(&emoji_msg, ChatChunkPolicy::new(36, 10)).unwrap();
        assert!(chunks.len() >= 3);
        assert_eq!(chunks.concat(), emoji_msg);

        let too_many = chunk_markdown_message(&emoji_msg, ChatChunkPolicy::new(36, 2));
        assert!(matches!(too_many, Err(ChatChunkError::TooManyParts { .. })));
    }
}
