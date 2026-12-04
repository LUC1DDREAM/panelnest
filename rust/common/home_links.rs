use aidoku::{HomeComponent, HomeComponentValue, Link, LinkValue, Listing};

/// Render links immediately without fetching each listing's first page.
pub fn listing_links(title: &str, listings: impl IntoIterator<Item = Listing>) -> HomeComponent {
	HomeComponent {
		title: Some(title.into()),
		value: HomeComponentValue::Links(
			listings
				.into_iter()
				.map(|listing| Link {
					title: listing.name.clone(),
					value: Some(LinkValue::Listing(listing)),
					..Default::default()
				})
				.collect(),
		),
		..Default::default()
	}
}
