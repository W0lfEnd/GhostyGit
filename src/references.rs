#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Head,
    Local,
    Remote,
    Tag,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference<'a> {
    pub name: &'a str,
    pub kind: Kind,
}

impl Kind {
    pub fn color(self) -> u32 {
        match self {
            Self::Head => 0xf5d273,
            Self::Local => 0x5fad65,
            Self::Remote => 0xb589ec,
            Self::Tag | Self::Other => 0x868a91,
        }
    }
}

/// Git's full decoration names avoid ambiguity between local and remote branches.
pub fn parse(decorations: &str) -> Vec<Reference<'_>> {
    let mut refs = Vec::new();
    for mut name in decorations.split(", ").filter(|name| !name.is_empty()) {
        if let Some(branch) = name.strip_prefix("HEAD -> ") {
            refs.push(Reference {
                name: "HEAD",
                kind: Kind::Head,
            });
            name = branch;
        }
        let (name, kind) = if name == "HEAD" {
            (name, Kind::Head)
        } else if let Some(name) = name.strip_prefix("refs/heads/") {
            (name, Kind::Local)
        } else if let Some(name) = name.strip_prefix("refs/remotes/") {
            (name, Kind::Remote)
        } else if let Some(name) = name
            .strip_prefix("tag: refs/tags/")
            .or_else(|| name.strip_prefix("tag: "))
        {
            (name, Kind::Tag)
        } else {
            (name, Kind::Other)
        };
        refs.push(Reference { name, kind });
    }
    refs
}

pub struct CompactLabel<'a> {
    pub name: &'a str,
    pub colors: Vec<u32>,
    pub detached: bool,
}

/// Ported from GitRefManager.groupForTable and SimpleRefGroup for compact labels.
pub fn compact<'a>(refs: &[Reference<'a>], current_branch: &str) -> CompactLabel<'a> {
    let rank = |reference: &&Reference<'_>| match reference.kind {
        Kind::Head => 0,
        Kind::Local if reference.name == current_branch => 1,
        Kind::Local if matches!(reference.name, "main" | "master") => 2,
        Kind::Remote if matches!(reference.name, "origin/main" | "origin/master") => 3,
        Kind::Local => 4,
        Kind::Remote => 5,
        Kind::Tag => 6,
        Kind::Other => 7,
    };
    let mut sorted: Vec<_> = refs.iter().collect();
    sorted.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(b.name)));
    let name = sorted
        .iter()
        .find(|r| r.kind != Kind::Head)
        .map_or("", |r| {
            if matches!(r.kind, Kind::Local | Kind::Remote) {
                r.name
            } else {
                ""
            }
        });
    let mut colors = Vec::new();
    for kind in [
        Kind::Head,
        Kind::Local,
        Kind::Remote,
        Kind::Tag,
        Kind::Other,
    ] {
        colors.extend(std::iter::repeat_n(
            kind.color(),
            refs.iter().filter(|r| r.kind == kind).count().min(2),
        ));
    }
    CompactLabel {
        name,
        colors,
        detached: current_branch == "HEAD" && refs.iter().any(|r| r.kind == Kind::Head),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_names_keep_a_local_origin_branch_distinct_from_a_remote() {
        let refs = parse(
            "HEAD -> refs/heads/origin/main, refs/remotes/origin/main, tag: refs/tags/v1, refs/heads/a,b",
        );
        assert_eq!(
            refs[1],
            Reference {
                name: "origin/main",
                kind: Kind::Local
            }
        );
        assert_eq!(
            refs[2],
            Reference {
                name: "origin/main",
                kind: Kind::Remote
            }
        );
        assert_eq!(
            refs[3],
            Reference {
                name: "v1",
                kind: Kind::Tag
            }
        );
        assert_eq!(refs[4].name, "a,b");
        let label = compact(&refs, "origin/main");
        assert_eq!(label.name, "origin/main");
        assert_eq!(
            label.colors,
            [
                Kind::Head.color(),
                Kind::Local.color(),
                Kind::Local.color(),
                Kind::Remote.color(),
                Kind::Tag.color()
            ]
        );
    }

    #[test]
    fn labels_prefer_the_current_branch_and_hide_tag_names_by_default() {
        let refs = parse("refs/heads/master, refs/heads/feature, tag: refs/tags/v2");
        assert_eq!(compact(&refs, "feature").name, "feature");
        assert_eq!(compact(&parse("tag: refs/tags/v2"), "master").name, "");
        assert!(compact(&parse("HEAD, tag: refs/tags/v2"), "HEAD").detached);
        assert!(parse("").is_empty());
    }
}
