use std::collections::HashSet;
#[derive(serde::Deserialize, Clone)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub unread: bool,
    pub link: String,
}
#[derive(Default)]
pub struct Feed(Option<HashSet<String>>);
impl Feed {
    pub fn fresh(&mut self, items: Vec<Item>) -> Vec<Item> {
        let first = self.0.is_none();
        let seen = self.0.get_or_insert_with(HashSet::new);
        let mut fresh: Vec<_> = items
            .iter()
            .filter(|i| seen.insert(i.id.clone()) && i.unread && !first)
            .cloned()
            .collect();
        if seen.len() > 2000 {
            *seen = items.into_iter().map(|i| i.id).collect();
        }
        if fresh.len() > 3 {
            let count = fresh.len();
            fresh.truncate(1);
            fresh[0] = Item {
                id: String::new(),
                title: "Figma".into(),
                subtitle: format!("{count} new notifications"),
                text: String::new(),
                unread: true,
                link: String::new(),
            };
        }
        fresh
    }
}
#[test]
fn baseline_and_dedupe() {
    let mut feed = Feed::default();
    let item = |id: &str, unread| Item {
        id: id.into(),
        unread,
        title: String::new(),
        subtitle: String::new(),
        text: String::new(),
        link: String::new(),
    };
    assert!(feed.fresh(vec![item("old", true)]).is_empty());
    assert_eq!(
        feed.fresh(vec![
            item("old", true),
            item("new", true),
            item("read", false)
        ])
        .len(),
        1
    );
    assert!(feed.fresh(vec![item("new", true)]).is_empty());
    assert_eq!(
        feed.fresh((0..4).map(|n| item(&n.to_string(), true)).collect())
            .len(),
        1
    );
}
