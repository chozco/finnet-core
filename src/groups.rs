//! Groups that are large enough to publish.

use std::collections::BTreeMap;

/// The fewest institutions with equity in a group. With one or two, the figure of the group is almost the one of a bank:
/// the others neither lose nor default.
const FEWEST: usize = 3;
const OTHERS: &str = "Otros";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub(crate) name: String,
    /// Positions in the list of institutions, in order.
    pub(crate) members: Vec<usize>,
}

#[derive(Default)]
struct Members {
    all: Vec<usize>,
    with_equity: usize,
}

/// Groups the institutions by name, in alphabetical order. Each one comes with its group and whether it had equity.
///
/// The groups with fewer than three institutions with equity go together, at the end, as `Otros`. If they are still too
/// few, the smallest of the rest joins them. Only a system with fewer than three has a group with fewer than three.
pub(crate) fn join_small<'a>(institutions: impl Iterator<Item = (&'a str, bool)>) -> Vec<Group> {
    let mut by_name: BTreeMap<&str, Members> = BTreeMap::new();
    for (institution, (name, has_equity)) in institutions.enumerate() {
        let members = by_name.entry(name).or_default();
        members.all.push(institution);
        members.with_equity += usize::from(has_equity);
    }
    let (small, mut groups): (Vec<_>, Vec<_>) = by_name
        .into_iter()
        .partition(|(name, members)| *name == OTHERS || members.with_equity < FEWEST);
    let mut others = Members::default();
    for (_, members) in small {
        others.join(members);
    }
    if !others.all.is_empty() && others.with_equity < FEWEST {
        // The first of the smallest: they are in alphabetical order. One is enough, because each has three.
        let size = |group: &usize| {
            let members = &groups[*group].1;
            (members.with_equity, members.all.len())
        };
        if let Some(smallest) = (0..groups.len()).min_by_key(size) {
            others.join(groups.remove(smallest).1);
        }
    }
    others.all.sort_unstable();
    if !others.all.is_empty() {
        groups.push((OTHERS, others));
    }
    groups
        .into_iter()
        .map(|(name, members)| Group {
            name: name.into(),
            members: members.all,
        })
        .collect()
}

impl Members {
    fn join(&mut self, other: Self) {
        self.all.extend(other.all);
        self.with_equity += other.with_equity;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name and the size of each group, for groups with these many institutions with equity and without it.
    fn joined_with(groups: &[(&str, usize, usize)]) -> Vec<(String, usize)> {
        let institutions = groups.iter().flat_map(|(name, with, without)| {
            let without = vec![(*name, false); *without];
            [without, vec![(*name, true); *with]].concat()
        });
        let joined = join_small(institutions);
        let mut all: Vec<usize> = joined
            .iter()
            .flat_map(|group| group.members.clone())
            .collect();
        all.sort_unstable();
        let institutions = groups.iter().map(|(_, with, without)| with + without).sum();
        assert_eq!(all, (0..institutions).collect::<Vec<_>>(), "each one once");
        joined
            .into_iter()
            .map(|g| (g.name, g.members.len()))
            .collect()
    }

    /// The same, when all of them have equity.
    fn joined(groups: &[(&str, usize)]) -> Vec<(String, usize)> {
        let all_with: Vec<_> = groups
            .iter()
            .map(|(name, size)| (*name, *size, 0))
            .collect();
        joined_with(&all_with)
    }

    fn sizes(groups: &[(&str, usize)]) -> Vec<(String, usize)> {
        groups
            .iter()
            .map(|(name, size)| (name.to_string(), *size))
            .collect()
    }

    #[test]
    fn ac_019_small_groups_go_together() {
        let groups = [("D", 1), ("B", 3), ("C", 2), ("A", 5)];
        assert_eq!(joined(&groups), sizes(&[("A", 5), ("B", 3), ("Otros", 3)]));
        assert_eq!(joined(&[("B", 3), ("A", 4)]), sizes(&[("A", 4), ("B", 3)]));
    }

    #[test]
    fn ac_019_two_banks_are_still_too_few() {
        assert_eq!(
            joined(&[("A", 5), ("B", 3), ("C", 2)]),
            sizes(&[("A", 5), ("Otros", 5)])
        );
        assert_eq!(joined(&[("A", 4), ("B", 1)]), sizes(&[("Otros", 5)]));
    }

    #[test]
    fn ac_019_a_tie_is_settled_by_size_and_then_by_name() {
        let groups = [("C", 3), ("B", 3), ("A", 4), ("D", 1)];
        assert_eq!(joined(&groups), sizes(&[("A", 4), ("C", 3), ("Otros", 4)]));
        // B and C have three with equity, and C is smaller. A has more with equity, although it is the smallest.
        let groups = [("A", 4, 0), ("B", 3, 3), ("C", 3, 2), ("D", 1, 0)];
        assert_eq!(
            joined_with(&groups),
            sizes(&[("A", 4), ("B", 6), ("Otros", 6)])
        );
    }

    #[test]
    fn ac_019_only_the_banks_with_equity_count() {
        // Three banks, and only two with equity.
        assert_eq!(
            joined_with(&[("A", 5, 0), ("B", 3, 4), ("C", 2, 1), ("D", 1, 0)]),
            sizes(&[("A", 5), ("B", 7), ("Otros", 4)])
        );
        // "Otros" has five banks and two with equity, so another one joins it.
        assert_eq!(
            joined_with(&[("A", 5, 0), ("B", 3, 0), ("C", 2, 3)]),
            sizes(&[("A", 5), ("Otros", 8)])
        );
    }

    #[test]
    fn ec_008_a_group_where_nobody_has_equity_joins_another() {
        assert_eq!(
            joined_with(&[("A", 4, 0), ("B", 0, 5), ("C", 3, 0)]),
            sizes(&[("A", 4), ("Otros", 8)])
        );
    }

    #[test]
    fn ac_019_a_system_with_too_few_is_one_group() {
        assert_eq!(joined(&[("A", 1), ("B", 1)]), sizes(&[("Otros", 2)]));
        assert_eq!(
            joined_with(&[("A", 1, 4), ("B", 1, 0), ("C", 0, 3)]),
            sizes(&[("Otros", 9)])
        );
        assert_eq!(joined_with(&[("A", 0, 3)]), sizes(&[("Otros", 3)]));
        assert_eq!(joined(&[]), []);
    }

    #[test]
    fn ec_009_a_group_already_called_otros() {
        let groups = [("Otros", 4), ("Privados", 3), ("Publicos", 1)];
        assert_eq!(joined(&groups), sizes(&[("Privados", 3), ("Otros", 5)]));
        assert_eq!(
            joined(&[("Otros", 3), ("Z", 3)]),
            sizes(&[("Z", 3), ("Otros", 3)])
        );
        // It has too few with equity.
        assert_eq!(
            joined_with(&[("Otros", 2, 2), ("Y", 4, 0), ("Z", 3, 0)]),
            sizes(&[("Y", 4), ("Otros", 7)])
        );
    }

    #[test]
    fn the_members_are_in_the_order_of_the_institutions() {
        let names = ["Z", "A", "A", "Z", "A", "Y"];
        let groups = join_small(names.into_iter().map(|name| (name, true)));
        assert_eq!(groups[0].members, [1, 2, 4]);
        assert_eq!(groups[1].members, [0, 3, 5]);
    }
}
