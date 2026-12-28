//! The copies an earlier `ns` wrote of skills it has since renamed or dropped, known by their text, so
//! a sync can take them away and leave a skill of the same name that a person wrote or changed.

use sha2::{Digest, Sha256};

use crate::skill;

/// Each such skill's old name, with the SHA-256 of every text a release shipped under it. No release
/// adds to them. For a skill that is renamed or dropped later, add its name and what this prints:
///
/// ```sh
/// for tag in $(git tag); do
///   file="$tag:skills/<name>/SKILL.md"
///   git cat-file -e "$file" 2>/dev/null && git show "$file" | sha256sum
/// done | sort -u
/// ```
const RETIRED: [(&str, &[&str]); 14] = [
    (
        "ns-build",
        &[
            "12a2cbc813f82bb0749cff8a91a4c07f9350e78bb057b6217e96aa25676713cd",
            "4eb117b82af0931519150d7fe7f29cf47c0eb35b6281f5fc2c89c0308af34295",
            "5db72b8de25e991547f17e2f83be96f30d0bb04573639c92f23ee499411e5a9f",
            "62727585512c1f3b7d7bf095fde90d95c353328be0dce006b8d536455581d959",
            "732cc8daca42071cc76c02678e7355909d3599ad61d84e9c54786947f7027189",
            "8a018b0c366f72d002e8282a4a82526329040bdc9d99ded69ae3a36586cec8ee",
            "aee5d1ff080765b5ce537d810ec3ba93851fc82e84f0fd06c3d1038daf88ddab",
            "cdcbe9c983bf9a39a8d8d5d2c60b0c0984f142d7b7c776ac194f0cc69a8da771",
            "d8b020ec23b95ea47d7dd4f9c5b30e7836768cb4109a83d4e676bd9ad42fa7e8",
            "e34b123d1092fd19ec6f0f91f278c9ae48f34e7c4b93aefca735c0dd89a91105",
            "ec67ddb0de0b53dc3ae6dc4a82116bbbff4aed313e9e85ae85a31c20b5f7d705",
        ],
    ),
    (
        "ns-design-doc",
        &[
            "5f5e573b67e7739235f35b724649f62b71c1fd22fb3d495d84bbffa7198fc2f2",
            "70b5dbaac38bd11999e588036e12993dcb6cafddd6bce0c29ac2bb1a5dfa19ee",
            "7dc8554792377df1896cb77bcf561ec95e27d6fbaf17d10d7b1880989835a575",
            "85a675f81c2be673f3707682e8f1f4f7763a463f756c5de95246f43e7e7e7c68",
            "95cb7fac48a3874328d949590b75eea921b667fcbbcf34fdfbabb657a1b5bfea",
            "ed4ecd65b6feb9d5678ef2c76eefc8cc4c2fbfa82a70b615efce5971fe646f0d",
        ],
    ),
    (
        "ns-idea-to-units",
        &["681b9d30344ad83f7ca0d6f1878f973988326e39b1039cb7b5208ff3742f5d7f"],
    ),
    (
        "ns-requirements",
        &[
            "265387ae771fdb482115193154713a3e018e72c68c1480b6d4a71f318ef4fb3a",
            "375dabd93e6cd6fa793246e23e6e44dfcdbdaae1900268d1a3f1a0a1d3d614b8",
            "5ca2f108f935c3f82c8240d3205ea1932611e098a4d7bb4fb9b33820deb9bf7f",
            "b4380952e46c8e7f1554d1f9feac958bd88a29ff3f533f1cf6e05449b1a4fe35",
            "c369d3ece5febd1768ac5c835c3e8eb377d6cfe01211c58ff36b741e7d684ec6",
            "e8edc0279cd3c8ee51fb01b289a5638ffc280bd137180cad4182bad8db39b531",
        ],
    ),
    (
        "ns-review",
        &[
            "13389a8b3e1ed7a2ccb885afa7e3a73130648189136dccc88135168b34db41b6",
            "16b1b700b0094d235b25f5f719c40d02436c0a3201ade1afc333dbe37d1fce5a",
            "5d36f2ac49550655f113cc51c151ae45ea50266d9140231137a4a21a76ddf00b",
            "65aa218b0ffab0270d0614e1e8078fd39d8826dbb2eb89600188ddda376298cc",
            "74aa91c62c8e08d93d870772c05bdde6c4a1a26526934631b30fb18bb4c98340",
            "89196b05160abfb81507a6ba3257416464f096651776892294c1a8438ce5ac78",
            "9aa7a09b2e7905dd87ea2828b2898b6d97984a3a532b3577d7b4cd997d91e15a",
            "a7bbdb53db89f30dcb98da89ca73eca2a4226e10a34dd62045df030a281098ec",
            "bea45815854babddc3bd7b72fcd941a0539515be6e4ff5b431bdafe7ff7bab1a",
            "d17d59946d99f9a6909bee9afc2fd74494422054a7c89bb2e067cd6e08460a91",
            "db6601e3f141ec527650553d9a59aef19ea39b6b666fd1556942af8626df1c97",
            "e65c9022b6511757cc83ec2b70a392d0bc785244d6a32e0a1483a05904b2856e",
        ],
    ),
    (
        "ns-verify",
        &[
            "09912ff0ccef2c1b0267051491610ed54167665ca036f89266584e06a1b70cdc",
            "0d597d5c4d087c72294b9a582aaa2388932016d8bceb6adbe36b72b525b279ea",
            "5134fa0f413964bad32724d8c6e0444d987f0d436001e20c4883f5da45c7b792",
            "5c3cccfba607fcab9a3628cc714c9081cdcf49c01b146dc728854b5ca282f83b",
            "6a9f078e38be1933595f24848a33876ba17c7eaf7061be5451089b6a021bcd41",
            "8775ffaaa60acdce43eeaa4d7731628381d026d61500882af08b4a838f9189dc",
            "aff8b9c2304e3b3c2008019e2eb49077c23e7aefdab493c5cbce7842b1577dd8",
            "b3da3eb5b731fb2ae4e399a8b33551987b14549327a1adc7de512038555395a3",
            "ca134e9ea628bd2a673a4699e6a5dd023d20934a7a941953de3975038f32b9be",
            "cbc08bc9ad79be1715f953c14b9e986ec3543e081df3f39b3aff69700d4b6e07",
            "cdfb7d99a2a082f844fe28a21765603d497c1f2daa82beb8dabda2b51f411ac2",
        ],
    ),
    (
        "ns-api-design",
        &[
            "2eda9dca8814988b21a9fe91670d0ab50b36484673c0d5b779cfd1d487365994",
            "8702604da2e3064f9101393f3f1305f45277fb5ec6b3d70cfcfaa80d176bce61",
        ],
    ),
    (
        "ns-architecture-design",
        &[
            "4a2cb0160e7ea5e1077be63c5485b253eeb32337265171078c1a4760a8974a85",
            "4b8c181d11dc2d99931900db96192668603c803285a832deafe1c95d4135b74f",
            "a039e7f2687ac5d37e04dc3aadcb789f97fdc4f99783adb426db4f079d2b22c4",
        ],
    ),
    (
        "ns-ci-design",
        &[
            "33ad0bad65ed987dddf51044a36c312aff8dec48fb8104dababa05beed32897e",
            "9eeca7b2780d84c28a6f104bbdaebec4b02f67abbc67c763ff900c22a8f0e5c9",
            "c1aa306cb15722e6aab871a2eb1f40ed7fef57ebdc1663fdbeceb0f49ea4d5f6",
        ],
    ),
    (
        "ns-cli-design",
        &[
            "2aa1cafa2e0bb8b5354621aa439526cc62ab4b6498f84f2220a9a0958eb9188b",
            "4c6cdfdfd8d63f8663bca70a5192ddb738330c516d9b4c8dbf0d83e00d80efb0",
            "5db55506852d2e75a0079a14bee002e28034e5234530693ff88f06b5d9cf0db3",
            "8114dcc57ed13dd5bec497f1d3abdd9a0d0fd605325d5f03cb3fb05d1de8178a",
        ],
    ),
    (
        "ns-permission-design",
        &["a4cec2d8321bbe4532249d567c66dee385e93652fe78d207377977386ea3a1de"],
    ),
    (
        "ns-service-design",
        &[
            "4563c0b3df818411d19427bb7b79da36d08ec4b541f911242e0431fa25fdd49d",
            "75f09992d276f885fc6b23b88fbc91f5f59a46c8eb20c84f8c21ef388859cfc8",
            "abfd828e789b582544a98d8cbb86025834c22490766df5eb44c5cb0f86f48cc9",
        ],
    ),
    (
        "ns-tdd",
        &[
            "4e6bcd4411bbf73d2fc3a710e2ba0a1956926b931f31497126e2fb8ae71d39fe",
            "5d4957eb6252614318727ba432ca37d4f82e4abb19d6f88aa4da89b858c824ee",
        ],
    ),
    (
        "ns-sdlc-verify",
        &["59ccd21f26ec86187a18b5af191b676ef7142dfeb662bf1d005dc5fb91897e48"],
    ),
];

/// Whether `name` is one that a skill of `ns` had and none has now.
pub fn name_is(name: &str) -> bool {
    RETIRED.iter().any(|(old, _)| *old == name)
}

/// The skill that does the work of the one that was called `name`. `None` when `name` is none that is
/// gone.
pub fn replacement(name: &str) -> Option<&'static str> {
    match name {
        "ns-idea-to-units" => Some(skill::INTENT),
        "ns-requirements" => Some(skill::SPEC),
        "ns-design-doc" => Some(skill::PLAN),
        "ns-build" | "ns-tdd" => Some(skill::BUILD),
        "ns-verify" | "ns-sdlc-verify" | "ns-review" => Some(skill::REVIEW),
        "ns-api-design" => Some("ns-design-api"),
        "ns-architecture-design" => Some("ns-design-architecture"),
        "ns-ci-design" => Some("ns-design-ci"),
        "ns-cli-design" => Some("ns-design-cli"),
        "ns-permission-design" => Some("ns-design-permission"),
        "ns-service-design" => Some("ns-design-service"),
        _ => None,
    }
}

/// The names of skills that are gone in `text`, each once, in its order.
pub fn named_in(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    // Whole names, for one that is in use can start with a retired one.
    for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
        if name_is(word) && !found.contains(&word) {
            found.push(word);
        }
    }
    found
}

/// Whether `text` is what a release wrote for the skill it called `name`, in a person's checkout or
/// in a unit's workspace, whose copy has one more line in its frontmatter.
pub fn text_is(name: &str, text: &str) -> bool {
    let shipped = text.replace("\r\n", "\n").replacen(
        "\ndisable-model-invocation: true\n---\n",
        "\n---\n",
        1,
    );
    let hash: String = Sha256::digest(shipped.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    RETIRED
        .iter()
        .any(|(old, hashes)| *old == name && hashes.contains(&hash.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ns-design-doc` as 0.19.1 shipped it.
    const RELEASED: &str = include_str!("../tests/fixtures/retired_skills/ns-design-doc.md");

    #[test]
    fn a_released_text_is_known_under_its_own_name_only() {
        let held = RELEASED.replacen("\n---\n", "\ndisable-model-invocation: true\n---\n", 1);
        assert_ne!(held, RELEASED);
        for text in [RELEASED, &held, &RELEASED.replace('\n', "\r\n")] {
            assert!(text_is("ns-design-doc", text));
            assert!(!text_is("ns-review", text));
        }
        assert!(!text_is(
            "ns-design-doc",
            &format!("{RELEASED}\nOne line more.\n")
        ));
        assert!(!text_is("ns-design-doc", ""));
    }

    #[test]
    fn no_skill_has_a_retired_name_or_speaks_of_one() {
        for (name, _) in skill::embedded() {
            assert!(!name_is(name), "{name}");
            let text = skill::load_for_unit(name).unwrap();
            assert_eq!(named_in(&text), Vec::<&str>::new(), "{name}");
        }
    }
    #[test]
    fn each_retired_name_has_a_skill_there_is_in_its_place() {
        for (name, _) in RETIRED {
            let new = replacement(name).unwrap_or_else(|| panic!("{name}"));
            assert!(skill::embedded().iter().any(|(n, _)| *n == new), "{new}");
        }
        assert_eq!(replacement("ns-sdlc-review"), None);
    }
}
