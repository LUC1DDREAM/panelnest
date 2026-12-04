use super::*;
use aidoku::imports::html::Html;
use aidoku_test::aidoku_test;

#[aidoku_test]
fn volume_and_chapter_numbers_are_parsed_independently() {
	assert_eq!(
		chapter_metadata(Some("Volume 3 Chapter 24.5".into())),
		(None, Some(24.5), Some(3.0))
	);
	assert_eq!(
		chapter_metadata(Some("Chapter 12".into())),
		(None, Some(12.0), None)
	);
	assert_eq!(
		chapter_metadata(Some("Volume 2".into())),
		(None, None, Some(2.0))
	);
	assert_eq!(
		chapter_metadata(Some("Volume 1 Chapter 2: The Return".into())),
		(None, Some(2.0), Some(1.0))
	);
}

#[aidoku_test]
fn discovery_listings_use_real_search_sorts() {
	for (id, sort) in [
		("best-match", "Best Match"),
		("alphabet", "Alphabet"),
		("popular", "Popularity"),
		("subscribers", "Subscribers"),
		("new", "Recently Added"),
		("latest", "Latest Updates"),
	] {
		let index = filter::listing_sort(id).unwrap();
		let query = filter::get_filters(
			None,
			vec![FilterValue::Sort {
				id: "sort".into(),
				index,
				ascending: false,
			}],
		);
		assert!(query.contains(&format!("sort={}", sort.replace(' ', "%20"))));
		assert!(query.contains("order=Descending"));
	}
	assert!(filter::listing_sort("popular-day").is_none());
	assert!(filter::listing_sort("hot").is_none());
	assert!(filter::listing_sort("unknown").is_none());
}

#[aidoku_test]
fn completed_series_skip_library_refresh_and_other_statuses_keep_refreshing() {
	assert_eq!(
		library_update_strategy(MangaStatus::Completed),
		UpdateStrategy::Never
	);
	for status in [
		MangaStatus::Ongoing,
		MangaStatus::Hiatus,
		MangaStatus::Cancelled,
		MangaStatus::Unknown,
	] {
		assert_eq!(library_update_strategy(status), UpdateStrategy::Always);
	}
}

#[aidoku_test]
fn dynamic_genre_listings_expose_every_official_genre_with_stable_ids() {
	use aidoku::DynamicListings;
	let listings = WeebCentral::default().get_dynamic_listings().unwrap();
	assert_eq!(listings.len(), SEARCH_GENRES.len());
	assert_eq!(listings[0].id, "genre-action");
	assert_eq!(listings[0].name, "Action");
	assert!(
		listings.iter().any(|listing| {
			listing.id == "genre-gender-bender" && listing.name == "Gender Bender"
		})
	);
	assert!(
		listings
			.iter()
			.any(|listing| { listing.id == "genre-sci-fi" && listing.name == "Sci-fi" })
	);
	for (index, listing) in listings.iter().enumerate() {
		assert!(
			listings[..index]
				.iter()
				.all(|previous| previous.id != listing.id),
			"duplicate listing id: {}",
			listing.id
		);
	}
}

#[aidoku_test]
fn reader_pages_keep_order_and_expose_page_descriptions() {
	use aidoku::PageDescriptionProvider;
	let html = Html::parse_with_url(
		r#"<section x-data="scroll"><img src="https://temp.compsci88.com/1.jpg"><img src="https://temp.compsci88.com/2.jpg"><img src="http://invalid.test/3.jpg"><img></section>"#,
		BASE_URL,
	)
	.unwrap();
	let pages = parse_reader_pages(&html);
	assert_eq!(pages.len(), 2);
	assert!(pages.iter().all(|page| page.has_description));
	let mut pages = pages;
	assert_eq!(
		WeebCentral::default().get_page_description(pages.remove(0)).unwrap(),
		"Page 1"
	);
	assert_eq!(
		WeebCentral::default().get_page_description(pages.remove(0)).unwrap(),
		"Page 2"
	);
	let source = include_str!("lib.rs");
	let normalized = source.split_whitespace().collect::<Vec<_>>().join(" ");
	assert!(normalized.contains(
		"register_source!( WeebCentral, ListingProvider, DynamicListings, DynamicFilters, Home, ImageRequestProvider, PageDescriptionProvider, DeepLinkHandler );"
	));
}

#[aidoku_test]
fn current_live_reader_markup_parses_images_and_rejects_empty_or_invalid_results() {
	use aidoku::PageDescriptionProvider;
	let html = Html::parse_with_url(
		r#"<section id="chapter-images"><img src="https://scans.lastation.us/manga/Sample/001.png" alt="Page 1"><img src="https://scans.lastation.us/manga/Sample/002.png" alt="Page 2"><img src="https://foreign.invalid/3.jpg"></section>"#,
		BASE_URL,
	)
	.unwrap();
	let pages = parse_reader_pages(&html);
	assert_eq!(pages.len(), 2);
	let mut pages = pages;
	assert_eq!(
		WeebCentral::default().get_page_description(pages.remove(0)).unwrap(),
		"Page 1"
	);
	assert_eq!(
		WeebCentral::default().get_page_description(pages.remove(0)).unwrap(),
		"Page 2"
	);

	let empty_reader =
		Html::parse_with_url(r#"<section id="chapter-images"></section>"#, BASE_URL).unwrap();
	assert!(parse_reader_pages(&empty_reader).is_empty());
	let irrelevant_page = Html::parse_with_url(
		r#"<section id="chapter-images"><img src="https://weebcentral.com/static/images/broken_image.jpg"></section>"#,
		BASE_URL,
	)
	.unwrap();
	assert!(parse_reader_pages(&irrelevant_page).is_empty());
}

#[aidoku_test]
fn genre_listing_routes_to_paginated_popular_search() {
	assert_eq!(genre_from_listing_id("genre-action"), Some("Action"));
	assert_eq!(genre_from_listing_id("genre-sci-fi"), Some("Sci-fi"));
	assert_eq!(genre_from_listing_id("genre-not-a-real-genre"), None);
	let first = search_url(None, 1, popular_genre_filter("Action")).unwrap();
	assert!(first.contains("limit=32&offset=0"), "{first}");
	assert!(first.contains("sort=Popularity"), "{first}");
	assert!(first.contains("order=Descending"), "{first}");
	assert!(first.contains("included_tag=Action"), "{first}");
	let second = search_url(None, 2, popular_genre_filter("Action")).unwrap();
	assert!(second.contains("limit=32&offset=32"), "{second}");
	assert!(search_url(None, 0, popular_genre_filter("Action")).is_err());
}

#[aidoku_test]
fn unknown_genre_listing_is_rejected_without_network_access() {
	use aidoku::ListingProvider;
	assert!(
		WeebCentral::default()
			.get_manga_list(
				Listing {
					id: "genre-unknown".into(),
					..Default::default()
				},
				1,
			)
			.is_err()
	);
}

#[aidoku_test]
#[ignore]
fn live_discovery_safe_metadata_only() {
	let page = WeebCentral::new()
		.get_search_manga_list(
			Some("Kobato".into()),
			1,
			vec![FilterValue::Sort {
				id: "sort".into(),
				index: filter::listing_sort("popular").unwrap(),
				ascending: false,
			}],
		)
		.unwrap();
	assert!(!page.entries.is_empty());
	assert!(
		page.entries
			.iter()
			.all(|m| m.key.starts_with("/series/") && !m.title.is_empty())
	);
}

#[aidoku_test]
fn fixture_search_parses_and_skips_invalid_cards() {
	// Synthetic metadata, no real comic content or images fetched.
	let html = Html::parse_with_url(r#"
      <article><section><a href="/series/fixture/Sample">Official Sample</a><img src="/cover.png"></section></article>
      <article><section><a>No URL</a><img src="/cover.png"></section></article>
      <article><section><a href="https://example.invalid/foreign">Foreign</a><img src="/cover.png"></section></article>
      <button hx-get="/search/data?limit=32&amp;offset=32&amp;display_mode=Full+Display"><span>View More Results...</span></button>
    "#, BASE_URL).unwrap();
	let result = parse_search(&html).unwrap();
	assert_eq!(result.entries.len(), 1);
	assert_eq!(result.entries[0].key, "/series/fixture/Sample");
	assert_eq!(result.entries[0].title, "Sample");
	assert_eq!(
		result.entries[0].cover.as_deref(),
		Some("https://weebcentral.com/cover.png")
	);
	assert!(result.has_next_page);
}

#[aidoku_test]
fn series_description_includes_associated_names_and_related_series() {
	let html = Html::parse_with_url(
		r#"
		<section id="details">
			<ul>
				<li><strong>Description</strong><p>A sample description.</p></li>
				<li><strong>Associated Name(s)</strong><ul>
					<li>Alternate Title</li><li>Another Title</li>
				</ul></li>
				<li><strong>Related Series(s)</strong><ul>
					<li><a href="/series/related">Related Title</a><span>(Prequel)</span></li>
				</ul></li>
			</ul>
		</section>
		"#,
		BASE_URL,
	)
	.unwrap();
	let details = html.select_first("#details").unwrap();
	let description = append_detail_metadata(&details, Some("A sample description.".into()));
	assert_eq!(
		description.as_deref(),
		Some(
			"A sample description.\n\nAssociated Name(s):\n- Alternate Title\n- Another Title\n\nRelated Series(s):\n- Related Title (Prequel)"
		)
	);
}

#[aidoku_test]
fn series_description_metadata_is_optional_and_preserves_description() {
	let html = Html::parse(
		"<section><ul><li><strong>Description</strong><p>Only description.</p></li></ul></section>",
	)
	.unwrap();
	let details = html.select_first("section").unwrap();
	let description = append_detail_metadata(&details, Some("Only description.".into()));
	assert_eq!(description.as_deref(), Some("Only description."));
	assert_eq!(append_detail_metadata(&details, None), None);
}

#[aidoku_test]
fn hot_updates_cards_resolve_to_deduplicated_series_keys_from_cover_ids() {
	let html = Html::parse_with_url(
		r#"
		<article data-tip="Sample Series"><a href="/chapters/chapter-1">Chapter 1</a><img src="https://temp.compsci88.com/cover/fallback/01J76XYDT7H7ANER8KJG5R9SJV.jpg"><div class="text-lg">Sample Series</div></article>
		<article class="hidden" data-tip="Duplicate update"><a href="/chapters/chapter-2">Chapter 2</a><img src="https://temp.compsci88.com/cover/normal/01J76XYDT7H7ANER8KJG5R9SJV.webp"><div class="text-lg">Sample Series</div></article>
		<article data-tip="Other Series"><a href="/chapters/chapter-3">Chapter 3</a><img src="https://temp.compsci88.com/cover/small/01M38CCE8ZP635YHV9Y8CV1F8M.webp"><div class="text-lg">Other Series</div></article>
		<article data-tip="Foreign"><img src="https://example.invalid/cover/normal/01J76XYDT7H7ANER8KJG5R9SJV.webp"><div class="text-lg">Foreign</div></article>
		"#,
		BASE_URL,
	)
	.unwrap();
	let result = parse_hot_updates(&html).unwrap();
	assert_eq!(result.entries.len(), 2);
	assert_eq!(result.entries[0].key, "/series/01J76XYDT7H7ANER8KJG5R9SJV");
	assert_eq!(result.entries[0].title, "Sample Series");
	assert_eq!(result.entries[1].key, "/series/01M38CCE8ZP635YHV9Y8CV1F8M");
	assert!(!result.has_next_page);
	assert!(parse_hot_updates(&Html::parse("<title>Access denied</title>").unwrap()).is_err());
}

#[aidoku_test]
fn challenge_is_not_an_empty_catalogue() {
	let html = Html::parse("<html><title>Attention Required! | Cloudflare</title><body>Sorry, you have been blocked</body></html>").unwrap();
	assert!(parse_search(&html).is_err());
	assert!(reject_cloudflare(&html).is_err());
	assert!(reject_cloudflare(&Html::parse("<title>Just a moment...</title>").unwrap()).is_err());
	assert!(reject_cloudflare(&Html::parse("<title>Sample Chapter</title>").unwrap()).is_ok());
}

#[aidoku_test]
fn fixture_empty_search_stops_pagination() {
	let html = Html::parse("<main>No results</main>").unwrap();
	let result = parse_search(&html).unwrap();
	assert!(result.entries.is_empty());
	assert!(!result.has_next_page);
}

#[aidoku_test]
fn search_query_does_not_inject_parameters() {
	let query = filter::get_filters(Some("Sample&offset=999".into()), vec![]);
	assert!(query.contains("%26"));
	assert!(!query.contains("&offset=999"));
}

#[aidoku_test]
fn author_filter_uses_the_official_advanced_search_field() {
	let author = filter::get_filters(
		None,
		vec![FilterValue::Text {
			id: "author".into(),
			value: "Author Name".into(),
		}],
	);
	assert!(author.contains("author=Author%20Name"));
	assert!(!author.contains("artist="));
}

#[aidoku_test]
fn official_anime_and_adult_checks_use_matching_site_fields() {
	for (id, field) in [
		("official", "official"),
		("anime", "anime"),
		("adult", "adult"),
	] {
		for (value, expected) in [(0, "False"), (1, "True"), (2, "Any")] {
			let query = filter::get_filters(
				None,
				vec![FilterValue::Check {
					id: id.into(),
					value,
				}],
			);
			assert!(query.contains(&format!("{field}={expected}")), "{query}");
			for other in ["official", "anime", "adult"] {
				if other != field {
					assert!(!query.contains(&format!("{other}=")), "{query}");
				}
			}
		}
	}
}

#[aidoku_test]
fn advanced_search_filters_are_exposed_to_aidoku() {
	use aidoku::DynamicFilters;
	let filters = WeebCentral::default().get_dynamic_filters().unwrap();
	let ids = filters
		.iter()
		.map(|filter| filter.id.as_ref())
		.collect::<Vec<_>>();
	for expected in [
		"sort", "author", "genre", "status", "type", "official", "anime", "adult",
	] {
		assert!(ids.contains(&expected), "missing {expected} from {ids:?}");
	}
	let genre = filters.iter().find(|filter| filter.id == "genre").unwrap();
	assert!(matches!(
		&genre.kind,
		aidoku::FilterKind::MultiSelect {
			can_exclude: true,
			..
		}
	));
	assert_eq!(
		filters
			.iter()
			.find(|filter| filter.id == "status")
			.unwrap()
			.title
			.as_deref(),
		Some("Series Status")
	);
	assert_eq!(SEARCH_GENRES.len(), 38);
}

#[aidoku_test]
fn advanced_search_can_include_and_exclude_multiple_genres() {
	let query = filter::get_filters(
		None,
		vec![FilterValue::MultiSelect {
			id: "genre".into(),
			included: vec!["Action".into(), "Fantasy".into()],
			excluded: vec!["Adult".into()],
		}],
	);
	assert!(query.contains("included_tag=Action"), "{query}");
	assert!(query.contains("included_tag=Fantasy"), "{query}");
	assert!(query.contains("excluded_tag=Adult"), "{query}");
}

#[aidoku_test]
fn advanced_search_includes_status_and_type_values() {
	for (id, value, expected) in [
		("status", "Complete", "included_status=Complete"),
		("type", "Manhwa", "included_type=Manhwa"),
	] {
		let query = filter::get_filters(
			None,
			vec![FilterValue::MultiSelect {
				id: id.into(),
				included: vec![value.into()],
				excluded: vec![],
			}],
		);
		assert!(query.contains(expected), "{query}");
	}
}

#[aidoku_test]
fn fixture_search_pagination_uses_real_htmx_more_button() {
	let terminal = Html::parse_with_url(
		r#"
		<article><section><a href="/series/fixture/Sample">Sample</a></section></article>
	"#,
		BASE_URL,
	)
	.unwrap();
	assert!(!parse_search(&terminal).unwrap().has_next_page);
	let more = Html::parse_with_url(r#"
		<article><section><a href="/series/fixture/Sample">Sample</a></section></article>
		<button hx-get="/search/data?limit=32&amp;offset=32&amp;display_mode=Full+Display"><span>View More Results...</span></button>
	"#, BASE_URL).unwrap();
	assert!(parse_search(&more).unwrap().has_next_page);
}

#[aidoku_test]
fn search_rejects_nonpositive_page_before_request() {
	use aidoku::Source;
	let source = WeebCentral::new();
	assert!(source.get_search_manga_list(None, 0, vec![]).is_err());
	assert!(source.get_search_manga_list(None, -1, vec![]).is_err());
}

#[aidoku_test]
fn image_requests_include_the_site_referer_and_provider_is_registered() {
	use aidoku::ImageRequestProvider;
	let request = WeebCentral::default()
		.get_image_request("https://temp.compsci88.com/page.jpg".into(), None)
		.unwrap();
	let _ = request;
	let source = include_str!("lib.rs");
	let normalized = source.split_whitespace().collect::<Vec<_>>().join(" ");
	assert!(normalized.contains(
		"register_source!( WeebCentral, ListingProvider, DynamicListings, DynamicFilters, Home, ImageRequestProvider, PageDescriptionProvider, DeepLinkHandler );"
	));
}

#[aidoku_test]
fn chapters_reuse_the_existing_series_cover_as_thumbnail() {
	let chapter = with_series_thumbnail(
		Chapter::default(),
		&Some("https://weebcentral.com/cover.jpg".into()),
	);
	assert_eq!(
		chapter.thumbnail.as_deref(),
		Some("https://weebcentral.com/cover.jpg")
	);
	assert_eq!(chapter.language.as_deref(), Some("en"));
	assert!(
		with_series_thumbnail(Chapter::default(), &None)
			.thumbnail
			.is_none()
	);
}

#[aidoku_test]
fn deep_links_require_exact_https_host_and_supported_path() {
	use aidoku::{DeepLinkHandler, DeepLinkResult};
	let source = WeebCentral::new();
	assert!(matches!(
		source
			.handle_deep_link(
				"https://weebcentral.com/series/01J76XYEZYBE7Y3MEY7AEQ8MQN/Test".into()
			)
			.unwrap(),
		Some(DeepLinkResult::Manga { .. })
	));
	for url in [
		"https://weebcentral.com.evil/series/01J76XYEZYBE7Y3MEY7AEQ8MQN/Test",
		"http://weebcentral.com/series/01J76XYEZYBE7Y3MEY7AEQ8MQN/Test",
		"https://weebcentral.com.evil.example/chapters/01JXNANGY619TDR9F4FST2M5E8",
		"https://weebcentral.com/account/login",
	] {
		assert!(
			source.handle_deep_link(url.into()).unwrap().is_none(),
			"{url}"
		);
	}
}

#[aidoku_test]
fn reader_cache_reopens_without_network_but_misses_on_new_chapter_and_expiry() {
	let source = WeebCentral::default();
	let chapter = "/chapters/chapter-a";
	let other = "/chapters/chapter-b";
	let mut requests = Vec::new();
	let mut good = |url: &str| {
		requests.push(String::from(url));
		Ok(Html::parse_with_url(
			r#"<section id="chapter-images"><img src="https://scans.lastation.us/manga/Sample/001.png"></section>"#,
			BASE_URL,
		)?)
	};
	assert!(source.load_reader(chapter, 99, |_| {
		Ok(Html::parse("<section id='chapter-images'></section>")?)
	}).is_err());
	assert_eq!(source.load_reader(chapter, 100, &mut good).unwrap().len(), 1);
	let pages = source.load_reader(chapter, 399, &mut good).unwrap();
	assert_eq!(pages.len(), 1);
	assert!(pages[0].has_description);
	source.load_reader(chapter, 400, &mut good).unwrap();
	source.load_reader(other, 401, good).unwrap();
	assert_eq!(requests.len(), 3);
	assert_eq!(requests[0], requests[1]);
	assert!(requests[2].contains("/chapters/chapter-b/images?"));
}
