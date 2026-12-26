//! The reply's columns as CSS stacks them (U21p11j): AssistantMessage's
//! `space-y-1` column and TaskBlock's `space-y-1.5` subagent message.
//!
//! The cards and ThinkingBlock are `my-2`, the limit panels `my-1`; a
//! `space-y-*` margin is a `:where()` rule (no specificity), so a block's
//! own margins win over it, and a text block (no margins of its own) gets
//! the column's as its bottom margin unless it is last. Block margins
//! collapse: two neighbours are the larger of their margins apart, and the
//! first block's top margin collapses through the column with the header's
//! `mb-*` above it. GPUI's flex columns add margins, so the columns here
//! have no gap and no margins on their blocks: [`gaps`] works out the
//! collapsed space before each block, and the column puts it there
//! (`rust/scripts/block-margins-layout.test.mjs` measures the TS).

/// What a column's child is to CSS's margins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    /// A text block: no margins of its own.
    Text,
    /// `my-2`: a card (ToolCall, TaskBlock, WorkflowBlock,
    /// ProposeGoalBlock) or a ThinkingBlock.
    Block,
    /// `my-1`: RateLimitHitPanel and OpusHighDemandPanel.
    Panel,
}

impl Flow {
    /// Its top and bottom margins in a column whose `space-y-*` is
    /// `space`, `last` when nothing follows it there.
    fn margins(self, space: f32, last: bool) -> (f32, f32) {
        match self {
            Flow::Text => (0., if last { 0. } else { space }),
            Flow::Block => (8., 8.),
            Flow::Panel => (4., 4.),
        }
    }
}

/// The collapsed space before each of `kinds` in a column whose
/// `space-y-*` is `space`, under a header whose bottom margin is `lead`
/// (the first entry is from the header's bottom), and the last block's
/// bottom margin, which leaves the column (`lead` with no blocks).
pub(crate) fn gaps(kinds: &[Flow], space: f32, lead: f32) -> (Vec<f32>, f32) {
    let n = kinds.len();
    let mut out = Vec::with_capacity(n);
    let mut above = lead;
    for (i, k) in kinds.iter().enumerate() {
        let (top, bottom) = k.margins(space, i + 1 == n);
        out.push(above.max(top));
        above = bottom;
    }
    (out, above)
}

#[cfg(test)]
mod tests {
    use super::Flow::{Block, Panel, Text};
    use super::gaps;

    /// The numbers `block-margins-layout.test.mjs` reads from Chromium:
    /// the top-level column (`space-y-1` under the header's `mb-1`).
    #[test]
    fn the_reply_columns_gaps_are_chromiums() {
        // Text, two cards, two texts, thinking, text: 4, 8, 8, 8, 4, 8, 8.
        let mixed = [Text, Block, Block, Text, Text, Block, Text];
        assert_eq!(gaps(&mixed, 4., 4.), (vec![4., 8., 8., 8., 4., 8., 8.], 0.));
        // A leading card is 8 below the header; a trailing one's margin
        // leaves the column.
        assert_eq!(gaps(&[Block, Block, Block], 4., 4.), (vec![8., 8., 8.], 8.));
        assert_eq!(gaps(&[Block, Text, Block], 4., 4.), (vec![8., 8., 8.], 8.));
    }

    /// The subagent's message: `space-y-1.5` under the label's `mb-0.5`.
    #[test]
    fn the_subagent_messages_gaps_are_chromiums() {
        let mixed = [Text, Block, Block, Text, Text, Block, Text];
        assert_eq!(gaps(&mixed, 6., 2.), (vec![2., 8., 8., 8., 6., 8., 8.], 0.));
        assert_eq!(gaps(&[Block, Block, Block], 6., 2.), (vec![8., 8., 8.], 8.));
        assert_eq!(gaps(&[Block, Text, Block], 6., 2.), (vec![8., 8., 8.], 8.));
    }

    /// A panel's `my-1` collapses with the text above it (4) and gives way
    /// to a card's 8; nothing at all leaves the header's margin.
    #[test]
    fn panels_and_an_empty_column() {
        assert_eq!(gaps(&[Text, Panel, Panel], 4., 4.), (vec![4., 4., 4.], 4.));
        assert_eq!(gaps(&[Block, Panel], 4., 4.), (vec![8., 8.], 4.));
        assert_eq!(gaps(&[], 4., 4.), (vec![], 4.));
    }
}
