#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, DynamicListings,
	Filter, FilterValue, HashMap, ImageRequestProvider, Listing, Manga,
	MangaPageResult, MangaStatus, NotificationHandler, Page, PageContent, PageContext,
	PageDescriptionProvider, Result, SelectFilter, SortFilter, Source, TextFilter, UpdateStrategy,
	Viewer, WebLoginHandler,
	alloc::{String, Vec, string::ToString, vec},
	imports::{
		html::{Document, Element},
		net::{Request, RequestError, TimeUnit, set_rate_limit},
		std::current_date,
	},
	prelude::*,
};
mod auth;

macro_rules! ensure {
	($condition:expr, $message:expr) => {
		if !$condition {
			bail!($message)
		}
	};
}
#[path = "../../common/home_links.rs"]
mod home_links;

const BASE_URL: &str = "https://hentaifox.com";
const USER_AGENT: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.2 Mobile/15E148 Safari/604.1";
const IS_IM: bool = false;

fn site_get(url: String) -> core::result::Result<Request, RequestError> {
	Ok(Request::get(url)?
		.header("User-Agent", USER_AGENT)
		.header("Accept-Encoding", "identity"))
}

fn site_post(url: &str, referer: &str) -> core::result::Result<Request, RequestError> {
	Ok(Request::post(url)?
		.header("User-Agent", USER_AGENT)
		.header("Accept-Encoding", "identity")
		.header("Referer", referer)
		.header("Origin", BASE_URL))
}

fn posted_age_seconds(label: &str) -> Option<i64> {
	let label = label.trim().strip_prefix("Posted:")?.trim();
	if label.eq_ignore_ascii_case("just now") {
		return Some(0);
	}
	if label.eq_ignore_ascii_case("yesterday") {
		return Some(86_400);
	}
	let mut parts = label.split_whitespace();
	let amount = parts.next()?.parse::<i64>().ok()?;
	let unit = parts.next()?.trim_end_matches('s');
	if !parts.next()?.eq_ignore_ascii_case("ago") || parts.next().is_some() || amount < 0 {
		return None;
	}
	let seconds_per_unit = match unit {
		"minute" => 60,
		"hour" => 3_600,
		"day" => 86_400,
		"week" => 604_800,
		"month" => 2_592_000,
		"year" => 31_536_000,
		_ => return None,
	};
	Some(amount.saturating_mul(seconds_per_unit))
}

fn posted_timestamp(doc: &Document) -> Option<i64> {
	let age = doc
		.select("span.i_text.pages")?
		.filter_map(|element| element.text())
		.find_map(|text| posted_age_seconds(&text))?;
	Some(current_date().saturating_sub(age))
}

const SIDEBAR_URL: &str = "https://hentaifox.com/includes/sidebar.php";
const SIDEBAR_LISTINGS: [(&str, &str, &str); 3] = [
	("most-faved", "Most Faved", "top_faved"),
	("most-fapped", "Most Fapped", "top_fapped"),
	("most-downloaded", "Most Downloaded", "top_downloaded"),
];
const POPULAR_TAGS_PATH: &str = "/tags/popular/";
const POPULAR_TAXONOMIES: [(&str, &str, &str); 5] = [
	("artists", "artist", "Artist"),
	("characters", "character", "Character"),
	("parodies", "parody", "Parody"),
	("groups", "group", "Group"),
	("languages", "language", "Language"),
];
const TEXT_TAXONOMIES: [(&str, &str, &str); 5] = [
	("tag-name", "tag", "Tag"),
	("artist-name", "artist", "Artist"),
	("character-name", "character", "Character"),
	("parody-name", "parody", "Parody"),
	("group-name", "group", "Group"),
];
fn key_from_url(url: &str) -> Option<String> {
	let path = url.strip_prefix(BASE_URL).unwrap_or(url);
	let path = path.split(['?', '#']).next()?;
	let key = path.strip_prefix("/gallery/")?.trim_end_matches('/');
	if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
		Some(key.into())
	} else {
		None
	}
}
fn image(el: &Element) -> Option<String> {
	["abs:data-src", "abs:src"]
		.iter()
		.find_map(|a| el.attr(a).filter(|v| v.starts_with("https://")))
}
fn gallery_artists(doc: &Document) -> Vec<String> {
	if IS_IM {
		doc.select("li")
			.map(|elements| {
				elements
					.filter(|element| {
						element
							.select_first(".tags_text")
							.and_then(|value| value.text())
							.is_some_and(|value| value.trim() == "Artists:")
					})
					.flat_map(|element| {
						element
							.select("a.tag")
							.map(|artists| {
								artists
									.filter_map(|artist| artist.own_text())
									.map(|artist| artist.trim().to_string())
									.filter(|artist| !artist.is_empty())
									.collect::<Vec<_>>()
							})
							.unwrap_or_default()
					})
					.collect()
			})
			.unwrap_or_default()
	} else {
		doc.select("ul.artists a")
			.map(|artists| {
				artists
					.filter_map(|artist| artist.own_text())
					.map(|artist| artist.trim().to_string())
					.filter(|artist| !artist.is_empty())
					.collect()
			})
			.unwrap_or_default()
	}
}
fn gallery_groups(doc: &Document) -> Vec<String> {
	if IS_IM {
		return Vec::new();
	}
	doc.select("ul.groups a")
		.map(|groups| {
			groups
				.filter_map(|group| group.own_text())
				.map(|group| group.trim().to_string())
				.filter(|group| !group.is_empty())
				.collect()
		})
		.unwrap_or_default()
}
fn description_with_groups(description: Option<String>, groups: &[String]) -> Option<String> {
	let description = description.unwrap_or_default();
	let previous_summary = if description.starts_with("Groups: ") {
		""
	} else {
		description.as_str()
	};
	let summary = previous_summary
		.split_once("\n\nGroups: ")
		.map_or(previous_summary, |(summary, _)| summary);
	let summary = summary.trim_end();
	let groups = groups.join(", ");
	match (summary.is_empty(), groups.is_empty()) {
		(true, true) => None,
		(false, true) => Some(summary.to_string()),
		(true, false) => Some(format!("Groups: {groups}")),
		(false, false) => Some(format!("{summary}\n\nGroups: {groups}")),
	}
}
fn parse_search(doc: &Document) -> MangaPageResult {
	let entries = doc
		.select("div.thumb")
		.map(|els| {
			els.filter_map(|el| {
				let key = key_from_url(&el.select_first(".inner_thumb a")?.attr("href")?)?;
				let title = el
					.select_first(".caption .g_title a, .caption a")
					.and_then(|element| element.text())
					.or_else(|| {
						el.select_first(".caption")
							.and_then(|element| element.text())
					})
					.or_else(|| {
						el.select_first(".inner_thumb img")
							.and_then(|image| image.attr("alt"))
							.filter(|title| !title.trim().is_empty())
					})?;
				if title.trim().is_empty() {
					return None;
				}
				Some(Manga {
					key,
					title,
					cover: el.select_first(".inner_thumb img").and_then(|e| image(&e)),
					content_rating: ContentRating::NSFW,
					status: MangaStatus::Completed,
					update_strategy: UpdateStrategy::Never,
					viewer: Viewer::RightToLeft,
					..Default::default()
				})
			})
			.collect()
		})
		.unwrap_or_default();
	MangaPageResult {
		entries,
		has_next_page: doc
			.select_first(".pagination li.active + li:not(.disabled) a, .pagination a[rel=next]")
			.is_some(),
	}
}
fn parse_favorites(doc: &Document, page: i32) -> Result<MangaPageResult> {
	ensure!(page > 0, "Invalid page");
	let mut result = parse_search(doc);
	if let Some(buttons) = doc.select(".pagination button[data-page]") {
		result.has_next_page = buttons
			.filter_map(|button| button.attr("data-page")?.parse::<i32>().ok())
			.any(|next_page| next_page > page);
	}
	Ok(result)
}
fn faplist_url(page: i32) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	Ok(if page == 1 {
		format!("{BASE_URL}/faplist/")
	} else {
		format!("{BASE_URL}/faplist/pag/{page}/")
	})
}
fn is_faplist_url(url: &str, page: i32) -> bool {
	url == faplist_url(page).unwrap_or_default()
}
fn parse_faplist(doc: &Document) -> Result<MangaPageResult> {
	let result = parse_search(doc);
	if !result.entries.is_empty() {
		return Ok(result);
	}
	let is_empty = doc
		.select_first(".galleries_overview .alert.alert-info")
		.and_then(|element| element.text())
		.is_some_and(|text| text.to_ascii_lowercase().contains("faplist is empty"));
	ensure!(is_empty, "Faplist unavailable or site layout changed");
	Ok(MangaPageResult::default())
}
fn bookmarks_listing(logged_in: bool) -> Option<Listing> {
	logged_in.then(|| Listing {
		id: "bookmarks".into(),
		name: "Bookmarks".into(),
		..Default::default()
	})
}
fn faplist_listing(logged_in: bool) -> Option<Listing> {
	logged_in.then(|| Listing {
		id: "faplist".into(),
		name: "Faplist".into(),
		..Default::default()
	})
}
fn search_url(query: Option<&str>, page: i32) -> Result<String> {
	search_url_with_filters(query, page, &[])
}
fn taxonomy_url(kind: &str, slug: &str, page: i32, popular: bool) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	ensure!(
		POPULAR_TAXONOMIES
			.iter()
			.any(|(_, value, _)| *value == kind),
		"Unsupported gallery category"
	);
	ensure!(
		!slug.is_empty()
			&& slug.bytes().all(|byte| {
				byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
			}),
		"Invalid category"
	);
	Ok(if page == 1 {
		if popular {
			format!("{BASE_URL}/{kind}/{slug}/popular/")
		} else {
			format!("{BASE_URL}/{kind}/{slug}/")
		}
	} else if popular {
		format!("{BASE_URL}/{kind}/{slug}/popular/pag/{page}/")
	} else {
		format!("{BASE_URL}/{kind}/{slug}/pag/{page}/")
	})
}
fn taxonomy_text_slug(value: &str) -> Result<String> {
	let mut slug = String::new();
	for character in value.trim().chars() {
		if !character.is_ascii() {
			bail!("Enter an ASCII site name or slug");
		}
		let character = character.to_ascii_lowercase();
		if character.is_ascii_alphanumeric() || character == '.' {
			slug.push(character);
		} else if !slug.is_empty() && !slug.ends_with('-') {
			slug.push('-');
		}
	}
	while slug.ends_with('-') {
		slug.pop();
	}
	ensure!(
		!slug.is_empty() && slug != "." && slug != ".." && !slug.contains(".."),
		"Invalid taxonomy name or slug"
	);
	Ok(slug)
}
fn tag_url(slug: &str, page: i32, popular: bool) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	ensure!(
		!slug.is_empty()
			&& slug != "."
			&& slug != ".."
			&& !slug.contains("..")
			&& slug.bytes().all(|byte| {
				byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
			}),
		"Invalid tag"
	);
	let popular_path = if popular { "popular/" } else { "" };
	Ok(if page == 1 {
		format!("{BASE_URL}/tag/{slug}/{popular_path}")
	} else {
		format!("{BASE_URL}/tag/{slug}/{popular_path}pag/{page}/")
	})
}
fn search_url_with_filters(
	query: Option<&str>,
	page: i32,
	filters: &[FilterValue],
) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	let query = query.unwrap_or("").trim();
	let popular = filters.iter().any(
		|filter| matches!(filter, FilterValue::Sort { id, index: 1, .. } if id.as_str() == "sort"),
	);
	let mut selected_taxonomies = Vec::new();
	for filter in filters {
		match filter {
			FilterValue::Select { id, value } if !value.is_empty() => {
				let kind = if id == "tag" {
					Some("tag")
				} else {
					POPULAR_TAXONOMIES
						.iter()
						.find(|(_, filter_id, _)| *filter_id == id)
						.map(|(_, kind, _)| *kind)
				};
				if let Some(kind) = kind {
					selected_taxonomies.push((kind, value.as_str().to_string()));
				}
			}
			FilterValue::Text { id, value } if !value.trim().is_empty() => {
				if matches!(id.as_str(), "author" | "artist") {
					selected_taxonomies.push(("artist", taxonomy_text_slug(value)?));
					continue;
				}
				if let Some((_, kind, _)) = TEXT_TAXONOMIES
					.iter()
					.find(|(filter_id, _, _)| *filter_id == id)
				{
					selected_taxonomies.push((*kind, taxonomy_text_slug(value)?));
				}
			}
			_ => {}
		}
	}
	ensure!(
		selected_taxonomies.len() <= 1,
		"Choose only one gallery category"
	);
	if !selected_taxonomies.is_empty() {
		let (kind, slug) = &selected_taxonomies[0];
		ensure!(query.is_empty(), "Clear text search to browse a category");
		return if *kind == "tag" {
			tag_url(slug, page, popular)
		} else {
			taxonomy_url(kind, slug, page, popular)
		};
	}
	if query.is_empty() && !popular {
		return Ok(if IS_IM {
			format!("{BASE_URL}/?page={page}")
		} else if page == 1 {
			format!("{BASE_URL}/")
		} else {
			format!("{BASE_URL}/page/{page}/")
		});
	}
	let mut escaped = String::new();
	for b in query.bytes() {
		if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
			escaped.push(b as char)
		} else {
			escaped.push_str(&format!("%{b:02X}"));
		}
	}
	let url = if IS_IM {
		format!(
			"{BASE_URL}/search/?lt=1&pp=0&dl=0&tr=0&m=1&d=1&w=1&i=1&a=1&g=1&en=1&jp=1&es=1&fr=1&kr=1&de=1&ru=1&key={escaped}&page={page}"
		)
	} else {
		format!("{BASE_URL}/search/?q={escaped}&page={page}")
	};
	Ok(if popular && !IS_IM {
		format!("{url}&sort=popular")
	} else {
		url
	})
}

fn search_filters() -> Vec<Filter> {
	let mut sort = SortFilter::default();
	sort.id = "sort".into();
	sort.title = Some("Sort".into());
	sort.can_ascend = false;
	sort.options = vec!["Latest".into(), "Popular".into()];
	sort.default = Some(aidoku::SortFilterDefault {
		index: 0,
		ascending: false,
	});
	let mut filters = vec![sort.into()];
	for (id, _, title) in TEXT_TAXONOMIES {
		let mut filter = TextFilter::default();
		filter.id = id.into();
		filter.title = Some(format!("Browse {title}").into());
		filter.placeholder = Some(format!("Enter a {title} name or slug").into());
		filters.push(filter.into());
	}
	filters
}
fn taxonomy_filter(id: &'static str, title: &'static str, values: Vec<(String, String)>) -> Filter {
	let mut filter = SelectFilter::default();
	filter.id = id.into();
	filter.title = Some(title.into());
	filter.options = vec!["Any".into()];
	filter.ids = Some(vec!["".into()]);
	for (name, slug) in values {
		filter.options.push(name.into());
		filter.ids.as_mut().unwrap().push(slug.into());
	}
	filter.default = Some("".into());
	filter.into()
}
fn update(doc: &Document, mut manga: Manga, details: bool, chapters: bool) -> Result<Manga> {
	let chapter_thumbnail = doc
		.select_first(if IS_IM { ".left_cover img" } else { ".cover img" })
		.and_then(|e| image(&e));
	manga.update_strategy = UpdateStrategy::Never;
	ensure!(
		!manga.key.is_empty() && manga.key.bytes().all(|b| b.is_ascii_digit()),
		"Invalid gallery key"
	);
	if details || chapters {
		ensure!(
			doc.select_first(".gallery_top h1, .gallery_first h1")
				.is_some(),
			"Gallery unavailable or site layout changed"
		);
	}
	if details {
		manga.title = doc
			.select_first(".gallery_top h1, .gallery_first h1")
			.and_then(|e| e.text())
			.filter(|s| !s.trim().is_empty())
			.ok_or(error!("Missing title"))?;
		manga.cover = doc
			.select_first(if IS_IM {
				".left_cover img"
			} else {
				".cover img"
			})
			.and_then(|e| image(&e));
		let names = |selector: &str| -> Vec<String> {
			doc.select(selector)
				.map(|els| {
					els.filter_map(|e| e.own_text())
						.filter(|s| !s.trim().is_empty())
						.collect()
				})
				.unwrap_or_default()
		};
		manga.artists = Some(gallery_artists(doc));
		manga.authors = manga.artists.clone();
		let groups = gallery_groups(doc);
		manga.description = description_with_groups(manga.description.take(), &groups);
		manga.tags = Some(if IS_IM {
			doc.select("li")
				.map(|els| {
					els.filter(|e| {
						e.select_first(".tags_text")
							.and_then(|v| v.text())
							.is_some_and(|v| v.trim() == "Tags:")
					})
					.flat_map(|e| {
						e.select("a.tag")
							.map(|els| els.filter_map(|a| a.own_text()).collect::<Vec<_>>())
							.unwrap_or_default()
					})
					.collect()
				})
				.unwrap_or_default()
		} else {
			names("ul.tags a")
		});
		manga.status = MangaStatus::Completed;
		manga.update_strategy = UpdateStrategy::Never;
		manga.content_rating = ContentRating::NSFW;
		manga.viewer = Viewer::RightToLeft;
		manga.url = Some(format!("{BASE_URL}/gallery/{}/", manga.key));
	}
	if chapters {
		manga.chapters = Some(vec![Chapter {
			key: manga.key.clone(),
			title: Some("Gallery".into()),
			chapter_number: Some(1.0),
			date_uploaded: posted_timestamp(doc),
			language: gallery_language(doc),
			thumbnail: chapter_thumbnail,
			url: Some(format!("{BASE_URL}/gallery/{}/", manga.key)),
			..Default::default()
		}]);
	}
	Ok(manga)
}
fn gallery_language(doc: &Document) -> Option<String> {
	let language_tags = doc
		.select(if IS_IM { "li" } else { "ul.languages" })?
		.filter(|item| {
			item.select_first(if IS_IM { ".tags_text" } else { ".i_text" })
				.and_then(|label| label.text())
				.is_some_and(|label| label.trim() == "Languages:")
		})
		.flat_map(|item| {
			item.select("a")
				.map(|tags| tags.filter_map(|tag| tag.own_text()).collect::<Vec<_>>())
				.unwrap_or_default()
		})
		.filter_map(|tag| match tag.trim().to_ascii_lowercase().as_str() {
			"chinese" => Some("zh"),
			"hindi" => Some("hi"),
			"indonesian" => Some("id"),
			"italian" => Some("it"),
			"javanese" => Some("jv"),
			"english" => Some("en"),
			"japanese" => Some("ja"),
			"korean" => Some("ko"),
			"norwegian" => Some("no"),
			"portuguese" => Some("pt"),
			"romanian" => Some("ro"),
			"german" => Some("de"),
			"russian" => Some("ru"),
			"sanskrit" => Some("sa"),
			"spanish" => Some("es"),
			"tagalog" => Some("tl"),
			"thai" => Some("th"),
			"turkish" => Some("tr"),
			"ukrainian" => Some("uk"),
			"vietnamese" => Some("vi"),
			"french" => Some("fr"),
			_ => None,
		})
		.collect::<Vec<_>>();
	if language_tags.len() == 1 {
		Some(language_tags[0].into())
	} else {
		None
	}
}
fn input(doc: &Document, id: &str) -> Result<String> {
	doc.select_first(&format!("input#{id}"))
		.and_then(|e| e.attr("value"))
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
		.ok_or_else(|| error!("Missing reader metadata: {id}"))
}

fn numeric(value: &str) -> bool {
	!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn page_count(doc: &Document) -> Result<usize> {
	// Older gallery layouts expose a hidden count; some layouts only
	// advertise a visible "Pages:" value alongside the reader link.
	let hidden = doc.select_first("input#load_pages")
		.and_then(|el| el.attr("value"));
	let visible = doc.select("span.i_text.pages").and_then(|labels| {
		labels.filter_map(|el| el.text()).find_map(|label| {
			label.trim().strip_prefix("Pages:").map(|v| v.trim().to_string())
		})
	});
	let parse = |value: &str| -> Result<usize> {
		let value = value.trim();
		ensure!(numeric(value), "Invalid page count");
		let count = value.parse::<usize>().map_err(|_| error!("Invalid page count"))?;
		ensure!(count > 0 && count <= 10000, "Invalid page count");
		Ok(count)
	};
	match (hidden, visible) {
		(Some(hidden), Some(visible)) => {
			let count = parse(&hidden)?;
			ensure!(count == parse(&visible)?, "Conflicting page counts");
			Ok(count)
		}
		(Some(value), None) | (None, Some(value)) => parse(&value),
		(None, None) => Err(error!("Missing reader page count")),
	}
}

fn image_host(url: &str) -> Result<&str> {
	let domain = BASE_URL.trim_start_matches("https://");
	let host = url
		.strip_prefix("https://")
		.and_then(|value| value.split_once('/').map(|(host, _)| host))
		.ok_or(error!("Invalid image URL"))?;
	// Covers, manifests and reader images now share i[digits].hentaifoxcd.com.
	// Keep the site and account request domains unchanged.
	let image_server = host.strip_suffix(".hentaifoxcd.com")
		.and_then(|label| label.strip_prefix('i'))
		.is_some_and(|suffix| suffix.len() <= 62 && suffix.bytes().all(|b| b.is_ascii_digit()));
	ensure!(
		host.split('.').all(|label| !label.is_empty() && label.len() <= 63
			&& !label.starts_with('-') && !label.ends_with('-')
			&& label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
			&& (image_server || host == domain || host.ends_with(&format!(".{domain}"))),
		"Unexpected image host"
	);
	Ok(host)
}

// The canonical reader route must identify the same gallery and a positive page.
// Only real reader URLs are accepted; no conversion from thumbnail filenames.
fn reader_parts(url: &str) -> Option<(&str, usize)> {
	let relative = url.strip_prefix(BASE_URL).unwrap_or(url);
	let path = relative.strip_prefix("/g/")?;
	let (id, number) = path.strip_suffix('/').unwrap_or(path).split_once('/')?;
	if !numeric(id) || !numeric(number) { return None; }
	let page = number.parse::<usize>().ok()?;
	(page > 0 && page <= 10000).then_some((id, page))
}

fn reader_referer(url: &str, context: Option<&PageContext>) -> Result<String> {
	let (gallery, _) = reader_parts(url).ok_or(error!("Invalid reader page URL"))?;
	let referer = format!("{BASE_URL}/gallery/{gallery}/");
	ensure!(
		context.is_some_and(|ctx| ctx.get("url") == Some(&referer)
			&& ctx.get("reader").is_some_and(|v| v == "1")),
		"Invalid reader page context"
	);
	Ok(referer)
}

fn reader_image(doc: &Document) -> Result<String> {
	let url = doc.select_first("img#gimg, img#fimg, img#readerImg")
		.and_then(|el| image(&el))
		.ok_or(error!("Reader page does not advertise an image"))?;
	image_host(&url)?;
	Ok(url)
}

fn page_extension(value: &str) -> Option<&'static str> {
	match value.split(',').next()? {
		"j" => Some("jpg"),
		"p" => Some("png"),
		"w" => Some("webp"),
		"g" => Some("gif"),
		"b" => Some("bmp"),
		_ => None,
	}
}

// A script can contain unrelated JSON calls, extra space or JSON.parse instead.
// Decode string literals only; never execute arbitrary site JavaScript.
fn manifest_candidate(tail: &str) -> Option<serde_json::Value> {
	let tail = tail.trim_start().strip_prefix('(')?.trim_start();
	let quote = *tail.as_bytes().first()?;
	if quote != b'\'' && quote != b'"' { return None; }
	let mut escaped = false;
	for (i, b) in tail.bytes().enumerate().skip(1) {
		if escaped { escaped = false; continue; }
		if b == b'\\' { escaped = true; continue; }
		if b != quote { continue; }
		if !tail[i + 1..].trim_start().starts_with(')') { return None; }
		return if quote == b'"' {
			let raw: String = serde_json::from_str(&tail[..=i]).ok()?;
			serde_json::from_str(&raw).ok()
		} else {
			serde_json::from_str(&tail[1..i]).ok()
		};
	}
	None
}

fn validated_manifest(doc: &Document, count: usize) -> Result<Vec<&'static str>> {
	let mut found = None;
	if let Some(scripts) = doc.select("script") {
		for script in scripts.filter_map(|el| el.html()) {
			for marker in ["$.parseJSON", "JSON.parse"] {
				for (i, matched) in script.match_indices(marker) {
					let tail = &script[i + matched.len()..];
					let Some(value) = manifest_candidate(tail) else { continue; };
					let Some(map) = value.as_object() else { continue; };
					if map.len() != count { continue; }
					let Some(exts) = (1..=count).map(|n| {
						page_extension(map.get(&n.to_string())?.as_str()?)
					}).collect::<Option<Vec<_>>>() else { continue; };
					if found.as_ref().is_some_and(|previous| previous != &exts) {
						bail!("Conflicting reader manifests");
					}
					found = Some(exts);
				}
			}
		}
	}
	found.ok_or(error!("Missing or incomplete reader manifest"))
}

fn parse_manifest_pages(doc: &Document, gallery_id: &str, count: usize) -> Result<Vec<Page>> {
	let id = input(doc, "load_id")?;
	let dir = input(doc, "load_dir")?;
	ensure!(
		numeric(&id) && dir.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
		"Invalid image path"
	);
	let host = if let Ok(server) = input(doc, "load_server") {
		ensure!(numeric(&server), "Invalid server");
		format!("m{server}.{}", BASE_URL.trim_start_matches("https://"))
	} else {
		let cover = doc.select_first(".cover img, .left_cover img")
			.and_then(|el| image(&el)).ok_or(error!("Missing image server"))?;
		image_host(&cover)?.to_string()
	};
	let exts = validated_manifest(doc, count)?;
	let mut page_context = PageContext::new();
	page_context.insert("url".into(), format!("{BASE_URL}/gallery/{gallery_id}/"));
	Ok(exts.into_iter().enumerate().map(|(i, ext)| Page {
		content: PageContent::url_context(
			format!("https://{host}/{dir}/{id}/{}.{ext}", i + 1),
			page_context.clone(),
		),
		has_description: true,
		..Default::default()
	}).collect())
}

// The fallback requires both a valid bounded page count and an explicitly
// advertised first reader page for the requested gallery. Resolve its actual
// image in get_image_request, one page at a time; don't guess CDN filenames.
fn parse_reader_pages(doc: &Document, gallery_id: &str, count: usize) -> Result<Vec<Page>> {
	if let Ok(id) = input(doc, "gallery_id") {
		ensure!(id == gallery_id, "Reader gallery mismatch");
	}
	let confirmed = doc.select("a[href]").is_some_and(|links| {
		links.filter_map(|link| link.attr("href"))
			.any(|href| reader_parts(&href) == Some((gallery_id, 1)))
	});
	ensure!(confirmed, "No verified reader page link");
	let mut context = PageContext::new();
	context.insert("url".into(), format!("{BASE_URL}/gallery/{gallery_id}/"));
	context.insert("reader".into(), "1".into());
	Ok((1..=count).map(|n| Page {
		content: PageContent::url_context(
			format!("{BASE_URL}/g/{gallery_id}/{n}/"),
			context.clone(),
		),
		has_description: true,
		..Default::default()
	}).collect())
}

fn parse_pages(doc: &Document, gallery_id: &str) -> Result<Vec<Page>> {
	ensure!(numeric(gallery_id), "Invalid gallery key");
	let count = page_count(doc)?;
	// Fast path remains unchanged for a complete manifest.
	match parse_manifest_pages(doc, gallery_id, count) {
		Ok(pages) => Ok(pages),
		Err(error) => {
			match parse_reader_pages(doc, gallery_id, count) {
				Ok(pages) => {
					aidoku::println!("[PanelNest reader] manifest unavailable; using verified reader links ({} pages)", count);
					Ok(pages)
				}
				Err(_) => {
					aidoku::println!("[PanelNest reader] manifest and reader link unavailable");
					Err(error)
				}
			}
		}
	}
}

// Check HTTP before treating a denial or error page as gallery/reader HTML.
fn checked_reader_document(url: String, referer: Option<&str>) -> Result<Document> {
	let mut request = site_get(url.clone())?;
	if let Some(referer) = referer { request = request.header("Referer", referer); }
	let response = request.send()?;
	let status = response.status_code();
	if !(200..300).contains(&status) {
		aidoku::println!("[PanelNest reader] HTTP {}", status);
		bail!("Reader HTTP {status}");
	}
	if let Some(content_type) = response.get_header("Content-Type") {
		ensure!(
			content_type.to_ascii_lowercase().starts_with("text/html")
				|| content_type.to_ascii_lowercase().starts_with("application/xhtml+xml"),
			"Unexpected reader response type"
		);
	}
	if let Some(final_url) = response.get_url() {
		// A redirect may add a trailing slash but must not change the canonical
		// gallery/reader identity or leave the configured site.
		ensure!(final_url.trim_end_matches('/') == url.trim_end_matches('/'), "Unexpected reader redirect");
	}
	Ok(response.get_html()?)
}
impl PageDescriptionProvider for GallerySource {
	fn get_page_description(&self, page: Page) -> Result<String> {
		let PageContent::Url(url, _) = page.content else {
			return Err(error!("Page does not contain an image URL"));
		};
		if let Some((_, page)) = reader_parts(&url) {
			return Ok(format!("Page {page}"));
		}
		let filename = url.rsplit('/').next().unwrap_or_default();
		let (number, extension) = filename
			.split_once('.')
			.ok_or_else(|| error!("Invalid page image URL"))?;
		if number.is_empty()
			|| !number.bytes().all(|byte| byte.is_ascii_digit())
			|| !matches!(extension, "jpg" | "png" | "webp" | "gif" | "bmp")
		{
			return Err(error!("Invalid page image URL"));
		}
		Ok(format!("Page {number}"))
	}
}
fn listing_url(id: &str, page: i32) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	match id {
		"latest" => search_url(None, page),
		"top-rated" => Ok(format!("{BASE_URL}/")),
		_ => bail!("Unsupported listing"),
	}
}
fn deep_link_key(url: &str) -> Option<String> {
	let rest = url.strip_prefix("https://")?;
	let (host, path) = rest.split_once('/')?;
	if host != BASE_URL.trim_start_matches("https://") || !path.starts_with("gallery/") {
		return None;
	}
	key_from_url(&format!("{BASE_URL}/{path}"))
}
fn deep_link_listing(url: &str) -> Option<Listing> {
	let rest = url.strip_prefix("https://")?;
	let (host, path) = rest.split_once('/')?;
	if host != BASE_URL.trim_start_matches("https://") {
		return None;
	}
	let path = path.split(['?', '#']).next()?;
	let path = path.strip_suffix('/').unwrap_or(path);
	let (slug, popular) = if let Some(tag_path) = path.strip_prefix("tag/") {
		if let Some(slug) = tag_path.strip_suffix("/popular") {
			(slug, true)
		} else {
			(tag_path, false)
		}
	} else {
		return None;
	};
	if slug.is_empty()
		|| !slug
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
	{
		return None;
	}
	Some(Listing {
		id: format!("{}{slug}", if popular { "tag-popular-" } else { "popular-tag-" }),
		name: format!("{}: {}", if popular { "Popular" } else { "Tag" }, slug.replace('-', " ")),
		..Default::default()
	})
}
fn sidebar_type(id: &str) -> Option<&'static str> {
	SIDEBAR_LISTINGS
		.iter()
		.find(|(listing_id, _, _)| *listing_id == id)
		.map(|(_, _, category)| *category)
}
fn popular_tag_slug(id: &str) -> Option<&str> {
	let slug = id.strip_prefix("popular-tag-")?;
	if !slug.is_empty()
		&& slug
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
	{
		Some(slug)
	} else {
		None
	}
}
fn popular_sorted_tag_slug(id: &str) -> Option<&str> {
	let slug = id.strip_prefix("tag-popular-")?;
	if !slug.is_empty()
		&& slug
			.bytes()
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
	{
		Some(slug)
	} else {
		None
	}
}
fn popular_tag_url(id: &str, page: i32, popular: bool) -> Result<String> {
	ensure!(page > 0, "Invalid page");
	let slug = if popular {
		popular_sorted_tag_slug(id)
	} else {
		popular_tag_slug(id)
	}
	.ok_or(error!("Unsupported listing"))?;
	let popular_path = if popular { "popular/" } else { "" };
	Ok(if page == 1 {
		format!("{BASE_URL}/tag/{slug}/{popular_path}")
	} else {
		format!("{BASE_URL}/tag/{slug}/{popular_path}pag/{page}/")
	})
}
fn parse_popular_tag_listings(doc: &Document) -> Result<Vec<Listing>> {
	let mut listings = Vec::new();
	if let Some(tags) = doc.select(".tags_overview .tag_item a.tag_btn") {
		for tag in tags.into_iter().take(50) {
			let Some(href) = tag.attr("href") else {
				continue;
			};
			let Some(slug) = href
				.strip_prefix("/tag/")
				.and_then(|value| value.strip_suffix('/'))
			else {
				continue;
			};
			if slug.is_empty()
				|| !slug
					.bytes()
					.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
				|| listings.iter().any(|listing: &Listing| {
					popular_tag_slug(&listing.id).is_some_and(|existing| existing == slug)
				}) {
				continue;
			}
			let Some(name) = tag
				.select_first("h3.list_tag")
				.and_then(|el| el.text())
				.filter(|name| !name.trim().is_empty())
			else {
				continue;
			};
			listings.push(Listing {
				id: format!("popular-tag-{slug}"),
				name: format!("Tag: {name}"),
				..Default::default()
			});
			listings.push(Listing {
				id: format!("tag-popular-{slug}"),
				name: format!("Popular: {name}"),
				..Default::default()
			});
		}
	}
	ensure!(
		!listings.is_empty(),
		"Popular tags unavailable or site layout changed"
	);
	Ok(listings)
}
fn parse_popular_taxonomy(doc: &Document, kind: &str) -> Result<Vec<(String, String)>> {
	ensure!(
		POPULAR_TAXONOMIES
			.iter()
			.any(|(_, value, _)| *value == kind),
		"Unsupported gallery category"
	);
	let prefix = format!("/{kind}/");
	let mut values = Vec::new();
	if let Some(tags) = doc.select(".tags_overview .tag_item a.tag_btn") {
		for tag in tags.into_iter().take(50) {
			let Some(href) = tag.attr("href") else {
				continue;
			};
			let Some(slug) = href
				.strip_prefix(&prefix)
				.and_then(|value| value.strip_suffix('/'))
			else {
				continue;
			};
			if slug.is_empty()
				|| !slug.bytes().all(|byte| {
					byte.is_ascii_lowercase()
						|| byte.is_ascii_digit()
						|| byte == b'-' || byte == b'.'
				}) {
				continue;
			}
			if values
				.iter()
				.any(|(_, existing): &(String, String)| existing == slug)
			{
				continue;
			}
			let Some(name) = tag
				.select_first("h3.list_tag")
				.and_then(|element| element.text())
				.filter(|name| !name.trim().is_empty())
			else {
				continue;
			};
			values.push((name, slug.into()));
		}
	}
	ensure!(!values.is_empty(), "Popular gallery categories unavailable");
	Ok(values)
}
fn parse_sidebar_items(doc: &Document) -> Result<MangaPageResult> {
	let entries = doc
		.select("div.item")
		.map(|els| {
			els.filter_map(|el| {
				let key = key_from_url(&el.select_first("a")?.attr("href")?)?;
				let img = el.select_first("img")?;
				let title = img.attr("alt").filter(|v| !v.trim().is_empty())?;
				Some(Manga {
					key,
					title,
					cover: image(&img),
					content_rating: ContentRating::NSFW,
					status: MangaStatus::Completed,
					update_strategy: UpdateStrategy::Never,
					viewer: Viewer::RightToLeft,
					..Default::default()
				})
			})
			.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	ensure!(
		!entries.is_empty(),
		"Sidebar ranking unavailable or layout changed"
	);
	Ok(MangaPageResult {
		entries,
		has_next_page: false,
	})
}
fn fetch_sidebar_listing(category: &str) -> Result<MangaPageResult> {
	ensure!(
		SIDEBAR_LISTINGS
			.iter()
			.any(|(_, _, value)| *value == category),
		"Unsupported sidebar ranking"
	);
	let response = site_get(format!("{BASE_URL}/"))?.send()?;
	ensure!(response.status_code() == 200, "HentaiFox homepage request failed");
	let cookie = response
		.get_header("set-cookie")
		.and_then(|header| php_session_cookie(&header))
		.ok_or(error!("Missing homepage session cookie"))?;
	let page = response.get_html()?;
	let token = sidebar_csrf_token(&page).ok_or(error!("Missing homepage CSRF token"))?;
	post_sidebar_listing(category, &token, &cookie)
}
fn sidebar_csrf_token(doc: &Document) -> Option<String> {
	doc.select_first("[name=csrf-token]")
		.and_then(|el| el.attr("content"))
		.filter(|value| !value.trim().is_empty())
}
fn php_session_cookie(header: &str) -> Option<String> {
	header
		.split([';', ','])
		.map(str::trim)
		.find(|part| {
			part.strip_prefix("PHPSESSID=")
				.is_some_and(|value| !value.is_empty())
		})
		.map(ToString::to_string)
}
fn sidebar_request(category: &str, token: &str, cookie: &str) -> Result<Request> {
	ensure!(
		SIDEBAR_LISTINGS
			.iter()
			.any(|(_, _, value)| *value == category),
		"Unsupported sidebar ranking"
	);
	Ok(site_post(SIDEBAR_URL, &format!("{BASE_URL}/"))?
		.header("Cookie", cookie)
		.header("X-Csrf-Token", token)
		.header("X-Requested-With", "XMLHttpRequest")
		.header("Content-Type", "application/x-www-form-urlencoded")
		.body(format!("type={category}")))
}
fn post_sidebar_listing(category: &str, token: &str, cookie: &str) -> Result<MangaPageResult> {
	let response = sidebar_request(category, token, cookie)?.send()?;
	ensure!(response.status_code() == 200, "HentaiFox sidebar request failed");
	parse_sidebar_items(&response.get_html()?)
}
fn latest_component(doc: &Document) -> Result<aidoku::HomeComponent> {
	let result = parse_search(doc);
	ensure!(
		!result.entries.is_empty(),
		"Latest unavailable or site layout changed"
	);
	Ok(aidoku::HomeComponent {
		title: Some("Latest".into()),
		value: aidoku::HomeComponentValue::Scroller {
			entries: result.entries.into_iter().map(Into::into).collect(),
			listing: Some(aidoku::Listing {
				id: "latest".into(),
				name: "Latest".into(),
				..Default::default()
			}),
		},
		..Default::default()
	})
}
fn parse_home(doc: &Document) -> Result<aidoku::HomeLayout> {
	let components = vec![latest_component(doc)?];
	let mut components = components;
	for (title, manga) in parse_daily_top_rated(doc) {
		components.push(aidoku::HomeComponent {
			title: Some(title.into()),
			value: aidoku::HomeComponentValue::Scroller {
				entries: vec![manga.into()],
				listing: None,
			},
			..Default::default()
		});
	}
	if let Ok(result) = parse_top_rated(doc) {
		components.push(aidoku::HomeComponent {
			title: Some("Top Rated".into()),
			value: aidoku::HomeComponentValue::MangaList {
				ranking: true,
				page_size: None,
				entries: result.entries.into_iter().map(Into::into).collect(),
				listing: Some(aidoku::Listing {
					id: "top-rated".into(),
					name: "Top Rated".into(),
					..Default::default()
				}),
			},
			..Default::default()
		});
	}
	Ok(aidoku::HomeLayout { components })
}

fn parse_daily_top_rated(doc: &Document) -> Vec<(&'static str, Manga)> {
	[
		("#today_content", "Daily Top Rated Today"),
		("#yesterday_content", "Daily Top Rated Yesterday"),
	]
	.into_iter()
	.filter_map(|(selector, title)| {
		let link = doc.select_first(selector)?;
		let key = key_from_url(&link.attr("href")?)?;
		let img = link.select_first("img")?;
		let title_text = img.attr("alt").filter(|value| !value.trim().is_empty())?;
		Some((
			title,
			Manga {
				key,
				title: title_text,
				cover: image(&img),
				content_rating: ContentRating::NSFW,
				status: MangaStatus::Completed,
				update_strategy: UpdateStrategy::Never,
				viewer: Viewer::RightToLeft,
				..Default::default()
			},
		))
	})
	.collect()
}

fn home_rankings() -> aidoku::HomeComponent {
	home_links::listing_links("Rankings", SIDEBAR_LISTINGS.iter().map(|&(id, title, _)| Listing {
		id: id.into(),
		name: title.into(),
		..Default::default()
	}))
}

fn home_with_rankings(doc: &Document) -> Result<aidoku::HomeLayout> {
	let mut home = parse_home(doc)?;
	home.components.push(home_rankings());
	Ok(home)
}

impl aidoku::Home for GallerySource {
	fn get_home(&self) -> Result<aidoku::HomeLayout> {
		let response = site_get(listing_url("latest", 1)?)?.send()?;
		ensure!(response.status_code() == 200, "HentaiFox homepage request failed");
		home_with_rankings(&response.get_html()?)
	}
}
impl aidoku::ListingProvider for GallerySource {
	fn get_manga_list(&self, listing: aidoku::Listing, page: i32) -> Result<MangaPageResult> {
		if listing.id == "faplist" {
			let url = faplist_url(page)?;
			let cookie = auth::valid_session()?;
			let response = site_get(url)?
				.header("Cookie", &cookie)
				.header("Referer", format!("{BASE_URL}/").as_str())
				.send()?;
			ensure!(
				response.status_code() == 200
					&& response.get_url().is_some_and(|url| is_faplist_url(&url, page)),
				"HentaiFox Faplist request failed"
			);
			return parse_faplist(&response.get_html()?);
		}
		if listing.id == "bookmarks" {
			ensure!(page > 0, "Invalid page");
			let cookie = auth::valid_session()?;
			let response = site_post(
				&format!("{BASE_URL}/includes/user_favs.php"),
				&format!("{BASE_URL}/profile/"),
			)?
				.header("Cookie", &cookie)
				.header("X-Requested-With", "XMLHttpRequest")
				.header("Content-Type", "application/x-www-form-urlencoded")
				.body(format!("page={page}"))
				.send()?;
			ensure!(
				response.status_code() == 200
					&& response.get_url().is_some_and(|url| {
						url.starts_with(&format!("{BASE_URL}/includes/user_favs.php"))
					}),
				"HentaiFox Bookmarks request failed"
			);
			return parse_favorites(&response.get_html()?, page);
		}
		let popular_tag = popular_sorted_tag_slug(&listing.id).is_some();
		if popular_tag || popular_tag_slug(&listing.id).is_some() {
			let doc = site_get(popular_tag_url(&listing.id, page, popular_tag)?)?.html()?;
			let result = parse_search(&doc);
			ensure!(
				!result.entries.is_empty(),
				"Tag listing unavailable or empty"
			);
			return Ok(result);
		}
		if let Some(category) = sidebar_type(&listing.id) {
			ensure!(page > 0, "Invalid page");
			return if page == 1 {
				fetch_sidebar_listing(category)
			} else {
				Ok(MangaPageResult::default())
			};
		}
		let url = listing_url(&listing.id, page)?;
		if listing.id == "top-rated" {
			if page > 1 {
				return Ok(MangaPageResult::default());
			}
			return parse_top_rated(&site_get(url)?.html()?);
		}
		let doc = site_get(url)?.html()?;
		let result = parse_search(&doc);
		ensure!(
			!result.entries.is_empty(),
			"Listing unavailable or site layout changed"
		);
		Ok(result)
	}
}
impl DynamicListings for GallerySource {
	fn get_dynamic_listings(&self) -> Result<Vec<Listing>> {
		let mut listings = SIDEBAR_LISTINGS
			.iter()
			.map(|(id, name, _)| Listing {
				id: (*id).into(),
				name: (*name).into(),
				..Default::default()
			})
			.collect::<Vec<_>>();
		let logged_in = auth::is_logged_in();
		if let Some(bookmarks) = bookmarks_listing(logged_in) {
			listings.push(bookmarks);
		}
		if let Some(faplist) = faplist_listing(logged_in) {
			listings.push(faplist);
		}
		if let Ok(response) = site_get(format!("{BASE_URL}{POPULAR_TAGS_PATH}"))
			.and_then(|request| request.html())
		{
			if let Ok(popular_tags) = parse_popular_tag_listings(&response) {
				listings.extend(popular_tags);
			}
		}
		Ok(listings)
	}
}
impl WebLoginHandler for GallerySource {
	fn handle_web_login(&self, _key: String, cookies: HashMap<String, String>) -> Result<bool> {
		auth::handle_web_login(cookies)
	}
}
impl NotificationHandler for GallerySource {
	fn handle_notification(&self, notification: String) {
		if notification == "login" && auth::is_login_setting_cleared() {
			auth::logout();
		}
	}
}
impl DeepLinkHandler for GallerySource {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(deep_link_key(&url)
			.map(|key| DeepLinkResult::Manga { key })
			.or_else(|| deep_link_listing(&url).map(DeepLinkResult::Listing)))
	}
}
impl DynamicFilters for GallerySource {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut filters = search_filters();
		for (directory, kind, title) in POPULAR_TAXONOMIES {
			let Ok(doc) = site_get(format!("{BASE_URL}/{directory}/popular/"))
				.and_then(|request| request.html())
			else {
				continue;
			};
			let Ok(values) = parse_popular_taxonomy(&doc, kind) else {
				continue;
			};
			filters.push(taxonomy_filter(kind, title, values));
		}
		if let Ok(doc) = site_get(format!("{BASE_URL}{POPULAR_TAGS_PATH}"))
			.and_then(|request| request.html())
		{
			if let Ok(listings) = parse_popular_tag_listings(&doc) {
				let values = listings
					.into_iter()
					.filter_map(|listing| {
						let slug = popular_tag_slug(&listing.id)?;
						let name = listing.name.strip_prefix("Tag: ")?;
						Some((name.into(), slug.into()))
					})
					.collect();
				filters.push(taxonomy_filter("tag", "Tag", values));
			}
		}
		Ok(filters)
	}
}

// The public homepage renders its default Top Rated sidebar server-side.
// Do not relabel it as daily popularity or request account-dependent rankings.
fn parse_top_rated(doc: &Document) -> Result<MangaPageResult> {
	ensure!(
		doc.select_first("#top_rated_btn.sidebar_btn_active")
			.is_some(),
		"Top Rated unavailable"
	);
	let entries = doc
		.select("#middle_sidebar div.item")
		.map(|els| {
			els.filter_map(|el| {
				let key = key_from_url(&el.select_first("a")?.attr("href")?)?;
				let img = el.select_first("img")?;
				let title = img.attr("alt").filter(|v| !v.trim().is_empty())?;
				Some(Manga {
					key,
					title,
					cover: image(&img),
					content_rating: ContentRating::NSFW,
					status: MangaStatus::Completed,
					update_strategy: UpdateStrategy::Never,
					viewer: Viewer::RightToLeft,
					..Default::default()
				})
			})
			.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	ensure!(
		!entries.is_empty(),
		"Top Rated unavailable or site layout changed"
	);
	Ok(MangaPageResult {
		entries,
		has_next_page: false,
	})
}

#[path = "../../common/cache.rs"]
mod cache;

#[derive(Default)]
struct GallerySource {
	pages: cache::Cache<Vec<cache::CachedPage>>,
}
impl Source for GallerySource {
	fn new() -> Self {
		set_rate_limit(1, 1, TimeUnit::Seconds);
		Self::default()
	}
	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let doc = site_get(search_url_with_filters(query.as_deref(), page, &filters)?)?.html()?;
		ensure!(
			doc.select_first(".galleries_overview, .lc_galleries, div.thumb, .pagination, .content, .container")
				.is_some(),
			"Search unavailable or layout changed"
		);
		Ok(parse_search(&doc))
	}
	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		manga.update_strategy = UpdateStrategy::Never;
		if !needs_details && !needs_chapters {
			return Ok(manga);
		}
		ensure!(
			!manga.key.is_empty() && manga.key.bytes().all(|b| b.is_ascii_digit()),
			"Invalid gallery key"
		);
		let doc = site_get(format!("{BASE_URL}/gallery/{}/", manga.key))?.html()?;
		let manga = update(&doc, manga, needs_details, needs_chapters)?;
		if let Ok(pages) = parse_pages(&doc, &manga.key) {
			self.pages.remember_pages(manga.key.clone(), current_date(), &pages);
		}
		Ok(manga)
	}
	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		ensure!(
			chapter.key == manga.key
				&& !chapter.key.is_empty()
				&& chapter.key.bytes().all(|b| b.is_ascii_digit()),
			"Invalid gallery key"
		);
		if let Some(pages) = self.pages.pages(&chapter.key, current_date()) {
			return Ok(pages);
		}
		let pages = parse_pages(
			&checked_reader_document(format!("{BASE_URL}/gallery/{}/", chapter.key), None)?,
			&chapter.key,
		)?;
		self.pages.remember_pages(chapter.key, current_date(), &pages);
		Ok(pages)
	}
}
impl ImageRequestProvider for GallerySource {
	fn get_image_request(&self, url: String, context: Option<PageContext>) -> Result<Request> {
		image_host(&url)?;
		if reader_parts(&url).is_some() {
			let referer = reader_referer(&url, context.as_ref())?;
			let doc = checked_reader_document(url.clone(), Some(&referer))?;
			let resolved = reader_image(&doc)?;
			return Ok(site_get(resolved)?.header("Referer", &url));
		}
		ensure!(
			!context.as_ref().is_some_and(|ctx| ctx.contains_key("reader")),
			"Invalid reader page URL"
		);
		let referer = match context {
			Some(context) => context
				.get("url")
			.cloned()
			.ok_or(error!("Image page context is missing its gallery URL"))?,
			None => format!("{BASE_URL}/"),
		};
		let path = referer
			.strip_prefix(BASE_URL)
			.ok_or(error!("Unexpected image referer"))?;
		if path != "/" {
			let gallery_id = path
				.strip_prefix("/gallery/")
				.and_then(|path| path.strip_suffix('/'))
				.ok_or(error!("Invalid image referer"))?;
			ensure!(
				!gallery_id.is_empty() && gallery_id.bytes().all(|byte| byte.is_ascii_digit()),
				"Invalid image referer"
			);
		}
		Ok(site_get(url)?.header("Referer", &referer))
	}
}
aidoku::register_source!(
	GallerySource,
	ImageRequestProvider,
	Home,
	ListingProvider,
	DynamicListings,
	DeepLinkHandler,
	DynamicFilters,
	PageDescriptionProvider,
	WebLoginHandler,
	NotificationHandler
);

#[cfg(test)]
mod tests;
