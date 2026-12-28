//! Groups that are large enough to publish.

use std::collections::BTreeMap;

/// The fewest institutions of a group. With one or two, the figure of the group is almost the one of a bank.
const FEWEST: usize = 3;
const OTHERS: &str = "Otros";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub(crate) name: String,
    /// Positions in the list of institutions, in order.
    pub(crate) members: Vec<usize>,
}

/// Groups the institutions by name, in alphabetical order. The groups with fewer than three go together, at the end, as
/// `Otros`. If they are still too few, the smallest of the rest joins them.
pub(crate) fn join_small<'a>(names: impl Iterator<Item = &'a str>) -> Vec<Group> {
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (institution, name) in names.enumerate() {
        by_name.entry(name).or_default().push(institution);
    }
    let is_small = |name: &str, members: &[usize]| name == OTHERS || members.len() < FEWEST;
    let (small, mut groups): (Vec<_>, Vec<_>) = by_name
        .into_iter()
        .partition(|(name, members)| is_small(name, members));
    let mut others: Vec<usize> = small.into_iter().flat_map(|(_, members)| members).collect();
    while (1..FEWEST).contains(&others.len()) {
        // The first of the smallest: they are in alphabetical order.
        let smallest = (0..groups.len()).min_by_key(|group| groups[*group].1.len());
        let Some(smallest) = smallest else { break };
        others.extend(groups.remove(smallest).1);
    }
    others.sort_unstable();
    if !others.is_empty() {
        groups.push((OTHERS, others));
    }
    groups
        .into_iter()
        .map(|(name, members)| Group {
            name: name.into(),
            members,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name and the size of each group, for groups of these sizes.
    fn joined(groups: &[(&str, usize)]) -> Vec<(String, usize)> {
        let names = groups.iter().flat_map(|(name, size)| vec![*name; *size]);
        let joined = join_small(names);
        let mut all: Vec<usize> = joined
            .iter()
            .flat_map(|group| group.members.clone())
            .collect();
        all.sort_unstable();
        let institutions = groups.iter().map(|(_, size)| size).sum();
        assert_eq!(all, (0..institutions).collect::<Vec<_>>(), "each one once");
        joined
            .into_iter()
            .map(|g| (g.name, g.members.len()))
            .collect()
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
    fn ac_019_a_tie_is_settled_by_name() {
        let groups = [("C", 3), ("B", 3), ("A", 4), ("D", 1)];
        assert_eq!(joined(&groups), sizes(&[("A", 4), ("C", 3), ("Otros", 4)]));
    }

    #[test]
    fn ac_019_a_system_of_two_banks_is_one_group() {
        assert_eq!(joined(&[("A", 1), ("B", 1)]), sizes(&[("Otros", 2)]));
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
    }

    #[test]
    fn the_members_are_in_the_order_of_the_institutions() {
        let names = ["Z", "A", "A", "Z", "A", "Y"];
        let groups = join_small(names.into_iter());
        assert_eq!(groups[0].members, [1, 2, 4]);
        assert_eq!(groups[1].members, [0, 3, 5]);
    }
}
