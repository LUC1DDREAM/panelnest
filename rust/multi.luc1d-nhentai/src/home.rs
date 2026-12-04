use crate::{NHentai, settings};
use aidoku::{
	Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider,
	Manga, Result, alloc::{Vec, vec}, prelude::*,
};

#[path = "../../common/home_links.rs"]
mod home_links;

const FEEDS: [(&str, &str); 4] = [
	("popular-today", "Popular Today"),
	("popular-week", "Popular This Week"),
	("popular", "Popular All Time"),
	("latest", "Latest"),
];

fn listing(index: usize, kind: ListingKind) -> Listing {
	let (id, title) = FEEDS[index];
	Listing { id: id.into(), name: title.into(), kind }
}

pub(crate) fn today_component(entries: Vec<Manga>) -> HomeComponent {
	let listing = listing(0, listing_kind());
	HomeComponent {
		title: Some(listing.name.clone()),
		value: HomeComponentValue::MangaList {
			ranking: true,
			page_size: Some(3),
			entries: entries.into_iter().map(Into::into).collect(),
			listing: Some(listing),
		},
		..Default::default()
	}
}

fn listing_kind() -> ListingKind {
	if settings::get_list_viewer() { ListingKind::List } else { ListingKind::Default }
}

fn load_home(mut fetch: impl FnMut(usize) -> Result<Vec<Manga>>) -> Result<HomeLayout> {
	let (preview, first) = match fetch(0) {
		Ok(entries) if !entries.is_empty() => (today_component(entries), 0),
		today => {
			let entries = match fetch(3) {
				Ok(entries) => entries,
				Err(latest_error) => return Err(today.err().unwrap_or(latest_error)),
			};
			let listing = listing(3, listing_kind());
			(HomeComponent {
				title: Some(listing.name.clone()),
				value: HomeComponentValue::Scroller {
					entries: entries.into_iter().map(Into::into).collect(),
					listing: Some(listing),
				},
				..Default::default()
			}, 3)
		}
	};
	let links = home_links::listing_links(
		"Browse",
		(0..FEEDS.len()).filter(|index| *index != first).map(|index| listing(index, listing_kind())),
	);
	Ok(HomeLayout { components: vec![preview, links] })
}

impl Home for NHentai {
	fn get_home(&self) -> Result<HomeLayout> {
		load_home(|index| Ok(self.get_manga_list(listing(index, listing_kind()), 1)?.entries))
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn home_fetches_one_feed_and_keeps_other_listings_as_links() {
	let mut calls = Vec::new();
	let home = load_home(|index| {
		calls.push(index);
		Ok(vec![Manga::default()])
	}).unwrap();
	assert_eq!(calls, [0]);
	assert_eq!(home.components[0].title.as_deref(), Some("Popular Today"));
	let HomeComponentValue::Links(links) = &home.components[1].value else {
		panic!("expected links to the optional feeds");
	};
	assert_eq!(links.len(), 3);
	assert!(matches!(&links[0].value, Some(aidoku::LinkValue::Listing(listing)) if listing.id == "popular-week"));
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn unavailable_today_uses_latest_not_unrelated_rankings() {
	let mut calls = Vec::new();
	let home = load_home(|index| {
		calls.push(index);
		if index == 0 { Err(error!("Fixture: Today unavailable")) } else { Ok(vec![Manga::default()]) }
	}).unwrap();
	assert_eq!(calls, [0, 3]);
	assert_eq!(home.components[0].title.as_deref(), Some("Latest"));
}
