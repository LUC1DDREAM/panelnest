#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, DynamicListings,
	Filter, FilterValue, HomeComponent, HomeComponentValue, HomeLayout, HomePartialResult,
	ImageRequestProvider, Listing, ListingKind, Manga, MangaPageResult, MangaStatus, Page,
	PageContent, PageContext, PageDescriptionProvider, Result, SelectFilter, SortFilter,
	SortFilterDefault, Source, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, collections::BTreeSet, string::ToString, vec},
	imports::{
		defaults::defaults_get,
		html::{Document, Element},
		net::{Request, TimeUnit, set_rate_limit},
		std::send_partial_result,
	},
	prelude::*,
};
use serde_json::Value;
const BASE: &str = "https://m.webtoons.com";

fn content_rating(value: &str) -> Option<ContentRating> {
	match value.trim() {
		"true" => Some(ContentRating::NSFW),
		"false" => Some(ContentRating::Safe),
		_ => None,
	}
}

fn card_content_rating(card: &Element) -> ContentRating {
	card.select_first(".image_wrap")
		.and_then(|element| element.attr("data-title-unsuitable-for-children"))
		.and_then(|value| content_rating(&value))
		.unwrap_or_default()
}

fn detail_content_rating(html: &Document) -> Option<ContentRating> {
	html.select("script")?.find_map(|script| {
		let script = script.html()?;
		let (_, value) = script.split_once("isMatureTitle")?;
		let (_, value) = value.split_once(':')?;
		let value = value
			.trim_start()
			.split(|character: char| !character.is_ascii_alphanumeric())
			.next()?;
		content_rating(value)
	})
}

fn library_update_strategy(status: MangaStatus) -> UpdateStrategy {
	if status == MangaStatus::Completed {
		UpdateStrategy::Never
	} else {
		UpdateStrategy::Always
	}
}

struct Webtoon;
fn locale_for_language_code(code: &str) -> &'static str {
	match code {
		"zh" => "zh-hant",
		"th" => "th",
		"id" => "id",
		"es" => "es",
		"fr" => "fr",
		"de" => "de",
		_ => "en",
	}
}
fn selected_language_code() -> &'static str {
	match defaults_get::<String>("language").as_deref() {
		Some("zh") => "zh",
		Some("th") => "th",
		Some("id") => "id",
		Some("es") => "es",
		Some("fr") => "fr",
		Some("de") => "de",
		_ => "en",
	}
}
fn selected_language() -> &'static str {
	locale_for_language_code(selected_language_code())
}
const GENRES: &[(&str, &str)] = &[
	("drama", "Drama"),
	("fantasy", "Fantasy"),
	("comedy", "Comedy"),
	("action", "Action"),
	("slice_of_life", "Slice of Life"),
	("romance", "Romance"),
	("super_hero", "Superhero"),
	("sf", "Sci-Fi"),
	("thriller", "Thriller"),
	("supernatural", "Supernatural"),
	("mystery", "Mystery"),
	("sports", "Sports"),
	("historical", "Historical"),
	("heartwarming", "Heartwarming"),
	("horror", "Horror"),
	("graphic_novel", "Graphic Novel"),
	("tiptoon", "Informative"),
];
const SORTS: &[(&str, &str)] = &[
	("MANA", "Popularity"),
	("LIKEIT", "Likes"),
	("UPDATE", "Date"),
];
const SEARCH_SCOPES: &[(&str, &str)] = &[
	("all", "All results"),
	("originals", "WEBTOON Originals"),
	("canvas", "CANVAS"),
];
fn discovery_path(id: &str) -> Option<String> {
	discovery_path_for_language(id, selected_language())
}
fn discovery_path_for_language(id: &str, language: &str) -> Option<String> {
	if !language
		.bytes()
		.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
	{
		return None;
	}
	let (genre, sort) = match id {
		"popular" => ("drama", "MANA"),
		"likes" => ("drama", "LIKEIT"),
		"date" => ("drama", "UPDATE"),
		_ if id.starts_with("genre-sort-") => {
			let value = id.strip_prefix("genre-sort-")?;
			let (slug, sort) = SORTS
				.iter()
				.find_map(|(sort, _)| value.strip_suffix(sort).map(|slug| (slug, *sort)))?;
			if !valid_genre_slug(slug) {
				return None;
			}
			(slug, sort)
		}
		_ => {
			let slug = id.strip_prefix("genre-")?;
			if !valid_genre_slug(slug) {
				return None;
			}
			(slug, "MANA")
		}
	};
	Some(format!("/{language}/genres/{genre}?sortOrder={sort}"))
}

fn valid_genre_slug(slug: &str) -> bool {
	!slug.is_empty()
		&& slug.bytes().all(|byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
		})
}

fn parse_discovery_options(
	language: &str,
	html: &Document,
) -> Option<(Vec<(String, String)>, Vec<(String, String)>)> {
	let genres = html
		.select("#genre_wrap ul[aria-label=genres] a[href*='/genres/']")?
		.filter_map(|el| {
			let href = el.attr("href")?;
			let path = href
				.strip_prefix("https://www.webtoons.com")
				.or_else(|| href.strip_prefix(BASE))?;
			let slug = path
				.strip_prefix(&format!("/{language}/genres/"))?
				.split(['?', '/'])
				.next()?;
			let label = el.text()?;
			if slug.is_empty() || label.trim().is_empty() {
				return None;
			}
			Some((slug.into(), label.trim().into()))
		})
		.collect::<Vec<_>>();
	if genres.is_empty() {
		return None;
	}
	let sorts = html
		.select(".sort_area a._sort_by_a[href*='sortOrder=']")?
		.filter_map(|el| {
			let href = el.attr("href")?;
			let path = href
				.strip_prefix("https://www.webtoons.com")
				.or_else(|| href.strip_prefix(BASE))?;
			let sort = parameter(path, "sortOrder")?;
			let label = el.text()?;
			let label = label.trim();
			if !SORTS.iter().any(|(known, _)| *known == sort) || label.is_empty() {
				return None;
			}
			Some((sort.into(), label.into()))
		})
		.collect::<Vec<_>>();
	if sorts.is_empty() {
		return None;
	}
	Some((genres, sorts))
}

fn discovery_options(language: &str) -> (Vec<(String, String)>, Vec<(String, String)>) {
	let parsed = request(&format!("/{language}/genres/drama?sortOrder=MANA"))
		.and_then(|request| Ok(request.html()?))
		.ok()
		.and_then(|html| parse_discovery_options(language, &html));
	parsed.unwrap_or_else(bundled_discovery_options)
}

fn bundled_discovery_options() -> (Vec<(String, String)>, Vec<(String, String)>) {
	(
		GENRES
			.iter()
			.map(|(slug, label)| ((*slug).into(), (*label).into()))
			.collect(),
		SORTS
			.iter()
			.map(|(sort, label)| ((*sort).into(), (*label).into()))
			.collect(),
	)
}

fn dynamic_genre_listings(
	genres: Vec<(String, String)>,
	sorts: Vec<(String, String)>,
) -> Vec<Listing> {
	let mut listings = Vec::new();
	for (slug, name) in genres {
		if GENRES.iter().any(|(known, _)| *known == slug) || !valid_genre_slug(&slug) {
			continue;
		}
		for (sort, _) in &sorts {
			if !SORTS.iter().any(|(known, _)| *known == sort.as_str()) {
				continue;
			}
			let display_sort = SORTS
				.iter()
				.find(|(known, _)| *known == sort.as_str())
				.map(|(_, label)| *label)
				.expect("validated WEBTOON sort");
			listings.push(Listing {
				id: format!("genre-sort-{slug}{sort}"),
				name: format!("{name}: By {display_sort}"),
				kind: ListingKind::Default,
			});
		}
	}
	listings
}
fn parameter<'a>(path: &'a str, name: &str) -> Option<&'a str> {
	path.split_once('?')?
		.1
		.split('&')
		.filter_map(|p| p.split_once('='))
		.find(|(k, _)| *k == name)
		.map(|(_, v)| v)
}
fn official_path(url: &str) -> Option<String> {
	let path = url
		.strip_prefix("https://www.webtoons.com")
		.or_else(|| url.strip_prefix(BASE))
		.unwrap_or(url);
	if !path.starts_with('/')
		|| path.starts_with("//")
		|| path.contains('\\')
		|| path.contains("..")
	{
		return None;
	}
	let id = parameter(path, "title_no")?;
	if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	Some(path.into())
}
fn episode_deep_link(path: &str) -> Option<(String, String)> {
	let title_no = parameter(path, "title_no")?.parse::<u64>().ok()?;
	let episode_no = parameter(path, "episode_no")?.parse::<u64>().ok()?;
	if title_no == 0 || episode_no == 0 {
		return None;
	}
	let route = path.split_once('?')?.0;
	let (series_route, episode_route) = route.rsplit_once("/ep-")?;
	let episode_slug = episode_route.strip_suffix("/viewer")?;
	if episode_slug.is_empty() || !episode_slug.bytes().all(|byte| byte.is_ascii_digit()) {
		return None;
	}
	Some((
		format!("{series_route}/list?title_no={title_no}"),
		path.into(),
	))
}
fn encode_query(query: &str) -> String {
	query
		.bytes()
		.map(|b| {
			if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
				format!("{}", b as char)
			} else {
				format!("%{b:02X}")
			}
		})
		.collect()
}
fn request(path: &str) -> Result<Request> {
	let url = if path.starts_with("/api/") {
		format!("{BASE}{path}")
	} else {
		format!(
			"https://www.webtoons.com{path}{}webtoon-platform-redirect=true",
			if path.contains('?') { "&" } else { "?" }
		)
	};
	Ok(Request::get(url)?.header("Referer", "https://m.webtoons.com/"))
}
fn parse_search(html: &Document) -> MangaPageResult {
	let mut entries: Vec<Manga> = Vec::new();
	if let Some(links) = html.select("a[href*=\"/list?title_no=\"]") {
		for el in links {
			let Some(key) = el.attr("href").and_then(|u| official_path(&u)) else {
				continue;
			};
			let Some(title) = el.select_first(".title, .subj").and_then(|e| e.text()) else {
				continue;
			};
			if title.trim().is_empty() || entries.iter().any(|m| m.key == key) {
				continue;
			}
			entries.push(Manga {
				url: Some(format!("{BASE}{key}")),
				key,
				title,
				content_rating: card_content_rating(&el),
				cover: el
					.select_first("img")
					.and_then(|e| e.attr("data-src").or_else(|| e.attr("src"))),
				viewer: Viewer::Webtoon,
				..Default::default()
			});
		}
	}
	MangaPageResult {
		entries,
		has_next_page: false,
	}
}
fn parse_details(mut m: Manga, h: &Document) -> Result<Manga> {
	let text = |s: &str| h.select_first(s).and_then(|e| e.text());
	m.title = text("h1.subj, .detail_header .subj")
		.ok_or_else(|| error!("WEBTOON details unavailable or restricted"))?;
	m.cover = h
		.select_first("meta[property='og:image']")
		.and_then(|e| e.attr("content"));
	m.description = text("#_asideDetail .summary, .summary");
	m.authors = text(".detail_header .author_area").map(|s| {
		s.replace("author info", "")
			.split(',')
			.map(|s| String::from(s.trim()))
			.filter(|s| !s.is_empty())
			.collect()
	});
	m.tags = text(".detail_header .genre").map(|s| vec![s]);
	if let Some(rating) = detail_content_rating(h) {
		m.content_rating = rating;
	}
	let status = text(".day_info").unwrap_or_default().to_lowercase();
	m.status = if status.contains("completed") {
		MangaStatus::Completed
	} else if status.contains("every") {
		MangaStatus::Ongoing
	} else {
		MangaStatus::Unknown
	};
	m.viewer = Viewer::Webtoon;
	m.url = Some(format!("{BASE}{}", m.key));
	Ok(m)
}
fn parse_episodes(v: Value, language: &str) -> Result<(Vec<Chapter>, Option<u64>)> {
	let result = v
		.get("result")
		.ok_or_else(|| error!("WEBTOON episode response missing result"))?;
	let list = result
		.get("episodeList")
		.and_then(Value::as_array)
		.ok_or_else(|| error!("WEBTOON episode list unavailable"))?;
	let mut chapters = Vec::new();
	for e in list {
		let path = e
			.get("viewerLink")
			.and_then(Value::as_str)
			.and_then(official_path)
			.ok_or_else(|| error!("Invalid episode URL"))?;
		let thumbnail = e
			.get("thumbnail")
			.and_then(Value::as_str)
			.filter(|path| path.starts_with('/') && !path.starts_with("//") && !path.contains("..") && !path.contains('\\'))
			.map(|path| format!("https://webtoon-phinf.pstatic.net{path}"));
		chapters.push(Chapter {
			key: path.clone(),
			url: Some(format!("{BASE}{path}")),
			title: e
				.get("episodeTitle")
				.and_then(Value::as_str)
				.map(String::from),
			chapter_number: e.get("episodeNo").and_then(Value::as_u64).map(|n| n as f32),
			date_uploaded: e
				.get("exposureDateMillis")
				.and_then(Value::as_i64)
				.map(|n| n / 1000),
			language: Some(language.into()),
			thumbnail,
			..Default::default()
		});
	}
	let next = result
		.get("nextCursor")
		.and_then(Value::as_u64)
		.filter(|n| *n > 0);
	Ok((chapters, next))
}
fn canvas_date_uploaded(value: &str) -> Option<i64> {
	let value = value.trim();
	let (year, month, day) = if value.contains('-') {
		let mut parts = value.split('-');
		let year = parts.next()?.parse::<i64>().ok()?;
		let month = parts.next()?.parse::<i64>().ok()?;
		let day = parts.next()?.parse::<i64>().ok()?;
		if parts.next().is_some() {
			return None;
		}
		(year, month, day)
	} else {
		let mut parts = value.split_whitespace();
		let month = match parts.next()?.trim_end_matches(',').to_ascii_lowercase().as_str() {
			"jan" | "january" => 1,
			"feb" | "february" => 2,
			"mar" | "march" => 3,
			"apr" | "april" => 4,
			"may" => 5,
			"jun" | "june" => 6,
			"jul" | "july" => 7,
			"aug" | "august" => 8,
			"sep" | "september" => 9,
			"oct" | "october" => 10,
			"nov" | "november" => 11,
			"dec" | "december" => 12,
			_ => return None,
		};
		let day = parts.next()?.trim_end_matches(',').parse::<i64>().ok()?;
		let year = parts.next()?.trim_end_matches(',').parse::<i64>().ok()?;
		if parts.next().is_some() {
			return None;
		}
		(year, month, day)
	};
	if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
		return None;
	}
	let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
	let days_in_month = match month {
		2 if leap => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	};
	if !(1..=days_in_month).contains(&day) {
		return None;
	}
	let adjusted_year = year - i64::from(month <= 2);
	let era = adjusted_year / 400;
	let year_of_era = adjusted_year - era * 400;
	let shifted_month = month + if month > 2 { -3 } else { 9 };
	let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
	let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
	Some((era * 146_097 + day_of_era - 719_468) * 86_400)
}
fn parse_canvas_episodes(
	html: &Document,
	page: u32,
	language: &str,
) -> Result<(Vec<Chapter>, bool)> {
	if page == 0 {
		return Err(error!("Invalid CANVAS episode page"));
	}
	let mut chapters = Vec::new();
	if let Some(links) = html.select("a.detail_list_link[href*='title_no=']") {
		for element in links {
			let Some(path) = element.attr("href").and_then(|href| official_path(&href)) else {
				continue;
			};
			let Some(title_no) = parameter(&path, "title_no")
				.and_then(|id| id.parse::<u64>().ok())
			else {
				continue;
			};
			let Some(episode_no) = parameter(&path, "episode_no")
				.and_then(|id| id.parse::<u64>().ok())
			else {
				continue;
			};
			if title_no == 0 || episode_no == 0 {
				continue;
			}
			let thumbnail = element
				.select_first("img")
				.and_then(|image| image.attr("data-src").or_else(|| image.attr("src")))
				.filter(|url| {
					url.starts_with("https://webtoon-phinf.pstatic.net/")
						&& !url.contains("..")
						&& !url.contains('\\')
				});
			chapters.push(Chapter {
				key: path.clone(),
				url: Some(format!("{BASE}{path}")),
				title: element
					.select_first(".subj")
					.and_then(|title| title.text())
					.map(String::from),
				chapter_number: Some(episode_no as f32),
				date_uploaded: element
					.select_first(".date")
					.and_then(|date| date.text())
					.and_then(|date| canvas_date_uploaded(&date)),
				language: Some(language.into()),
				thumbnail: thumbnail.map(String::from),
				..Default::default()
			});
		}
	}
	if chapters.is_empty() {
		return Err(error!("WEBTOON CANVAS episode list unavailable"));
	}
	let has_next = html
		.select(".paginate a[href*='page=']")
		.is_some_and(|links| {
			links.into_iter().any(|link| {
				link.attr("href")
					.and_then(|href| {
						parameter(&href, "page").and_then(|page| page.parse::<u32>().ok())
					})
					.is_some_and(|linked_page| linked_page > page)
			})
		});
	Ok((chapters, has_next))
}
fn parse_pages(h: &Document) -> Result<Vec<Page>> {
	let mut pages = Vec::new();
	if let Some(elements) = h.select("#_imageList img") {
		for element in elements {
			let Some(url) = element.attr("data-url") else {
				continue;
			};
			if !url.starts_with("https://") {
				continue;
			}
			let mut context = PageContext::new();
			context.insert("page_number".into(), (pages.len() + 1).to_string());
			pages.push(Page {
				content: PageContent::url_context(url, context),
				has_description: true,
				..Default::default()
			});
		}
	}
	if pages.is_empty() {
		return Err(error!(
			"No public WEBTOON pages: episode may require the app, login, or payment"
		));
	}
	Ok(pages)
}
impl PageDescriptionProvider for Webtoon {
	fn get_page_description(&self, page: Page) -> Result<String> {
		let PageContent::Url(_, Some(context)) = page.content else {
			return Err(error!("Page number context missing"));
		};
		let number = context
			.get("page_number")
			.and_then(|value| value.parse::<usize>().ok())
			.filter(|number| *number > 0)
			.ok_or_else(|| error!("Invalid page number context"))?;
		Ok(format!("Page {number}"))
	}
}
impl Source for Webtoon {
	fn new() -> Self {
		set_rate_limit(2, 1, TimeUnit::Seconds);
		Self
	}
	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		if page < 1 {
			return Err(error!("Invalid page"));
		}
		let scope = search_scope(&filters)?;
		if let Some(query) = query.filter(|q| !q.trim().is_empty()) {
			let path = search_path_for_language(&query, scope, page, selected_language())?;
			let html = request(&path)?.html()?;
			let mut result = parse_search(&html);
			result.has_next_page = has_search_next_page_for_scope(scope, &result, &html, page);
			return Ok(result);
		}
		if page > 1 {
			return Ok(MangaPageResult::default());
		}
		if scope != "all" {
			return Err(error!(
				"Enter a text query to search a specific WEBTOON catalog"
			));
		}
		Ok(parse_search(
			&request(&filtered_discovery_path(&filters)?)?.html()?,
		))
	}
	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let path = official_path(&manga.key).ok_or_else(|| error!("Invalid WEBTOON key"))?;
		let canvas = path.contains("/canvas/");
		let mut first_canvas_page = None;
		if needs_details {
			let html = request(&path)?.html()?;
			manga = parse_details(manga, &html)?;
			if needs_chapters {
				send_partial_result(&manga);
				if canvas {
					first_canvas_page = Some(html);
				}
			}
		}
		if needs_chapters {
			let id = parameter(&path, "title_no").ok_or_else(|| error!("Missing title number"))?;
			let mut chapters: Vec<Chapter> = Vec::new();
			let mut seen = BTreeSet::new();
			let language = selected_language_code();
			if canvas {
				// The public CANVAS HTML remains available when its episodes API returns HTTP 500.
				for batch in 0..100u32 {
					let page = batch + 1;
					let html = canvas_page_html(&path, page, &mut first_canvas_page, |path| {
						Ok(request(path)?.html()?)
					})?;
					let (entries, has_next) = parse_canvas_episodes(&html, page, language)?;
					let previous_len = chapters.len();
					for chapter in entries {
						if seen.insert(chapter.key.clone()) {
							chapters.push(chapter);
						}
					}
					if chapters.len() <= previous_len {
						return Err(error!("WEBTOON CANVAS pagination repeated"));
					}
					if !has_next {
						break;
					}
					if batch >= 99 {
						return Err(error!("WEBTOON CANVAS episode pagination limit exceeded"));
					}
				}
			} else {
				let mut cursor = 0;
				for batch in 0..100 {
					let value: Value = request(&format!(
						"/api/v1/webtoon/{id}/episodes?pageSize=100&cursor={cursor}"
					))?
					.json_owned()?;
					let (entries, next) = parse_episodes(value, language)?;
					for chapter in entries {
						if seen.insert(chapter.key.clone()) {
							chapters.push(chapter);
						}
					}
					match next {
						None => break,
						Some(next_cursor) if next_cursor > cursor => cursor = next_cursor,
						_ => return Err(error!("WEBTOON repeated pagination cursor")),
					}
					if batch == 99 {
						return Err(error!("WEBTOON episode pagination limit exceeded"));
					}
				}
			}
			chapters.reverse();
			manga.chapters = Some(chapters);
		}
		manga.update_strategy = library_update_strategy(manga.status);
		Ok(manga)
	}
	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let path =
			official_path(&chapter.key).ok_or_else(|| error!("Invalid WEBTOON chapter URL"))?;
		if parameter(&path, "title_no") != parameter(&manga.key, "title_no") {
			return Err(error!("Chapter does not belong to this series"));
		}
		parse_pages(&request(&path)?.html()?)
	}
}
impl ImageRequestProvider for Webtoon {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", "https://m.webtoons.com/"))
	}
}
fn discovery_component(id: &str, title: &str, entries: Vec<Manga>) -> aidoku::HomeComponent {
	aidoku::HomeComponent {
		title: Some(title.into()),
		subtitle: Some("Drama genre; site order (not a daily chart)".into()),
		value: aidoku::HomeComponentValue::Scroller {
			entries: entries.into_iter().take(20).map(Into::into).collect(),
			listing: Some(aidoku::Listing {
				id: id.into(),
				name: title.into(),
				..Default::default()
			}),
		},
	}
}
fn empty_discovery_component(title: &str) -> HomeComponent {
	HomeComponent {
		title: Some(title.into()),
		subtitle: Some("Drama genre; site order (not a daily chart)".into()),
		value: HomeComponentValue::empty_scroller(),
	}
}
fn browse_genres_component(genres: &[(String, String)]) -> HomeComponent {
	HomeComponent {
		title: Some("Browse Genres".into()),
		subtitle: Some("Genres from WEBTOON Discovery".into()),
		value: HomeComponentValue::Links(
			genres
				.iter()
				.map(|(slug, name)| aidoku::Link {
					title: name.clone(),
					value: Some(aidoku::LinkValue::Listing(Listing {
						id: format!("genre-{slug}"),
						name: name.clone(),
						..Default::default()
					})),
					..Default::default()
				})
				.collect(),
		),
	}
}
fn empty_home_layout() -> HomeLayout {
	let sections = [
		("popular", "Drama: By Popularity"),
		("likes", "Drama: By Likes"),
		("date", "Drama: By Date"),
	];
	HomeLayout {
		components: sections
			.iter()
			.map(|(_, title)| empty_discovery_component(title))
			.chain(core::iter::once(browse_genres_component(&[])))
			.collect(),
	}
}
impl DynamicFilters for Webtoon {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let (discovered_genres, discovered_sorts) = discovery_options(selected_language());
		let genres = discovered_genres
			.iter()
			.map(|(_, name)| Cow::Owned(name.clone()))
			.collect();
		let genre_ids = discovered_genres
			.iter()
			.map(|(slug, _)| Cow::Owned(slug.clone()))
			.collect();
		let sorts = discovered_sorts
			.iter()
			.map(|(_, label)| Cow::Owned(label.clone()))
			.collect();
		let scopes = SEARCH_SCOPES
			.iter()
			.map(|(_, label)| Cow::Borrowed(*label))
			.collect();
		let scope_ids = SEARCH_SCOPES
			.iter()
			.map(|(id, _)| Cow::Borrowed(*id))
			.collect();
		Ok(vec![
			SelectFilter {
				id: Cow::Borrowed("genre"),
				title: Some(Cow::Borrowed("Genre")),
				is_genre: true,
				options: genres,
				ids: Some(genre_ids),
				..Default::default()
			}
			.into(),
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort by")),
				can_ascend: false,
				options: sorts,
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("scope"),
				title: Some(Cow::Borrowed("Search in")),
				options: scopes,
				ids: Some(scope_ids),
				..Default::default()
			}
			.into(),
		])
	}
}
impl DynamicListings for Webtoon {
	fn get_dynamic_listings(&self) -> Result<Vec<Listing>> {
		let (genres, sorts) = discovery_options(selected_language());
		Ok(dynamic_genre_listings(genres, sorts))
	}
}
impl aidoku::ListingProvider for Webtoon {
	fn get_manga_list(&self, listing: aidoku::Listing, page: i32) -> Result<MangaPageResult> {
		let path = discovery_path(&listing.id).ok_or_else(|| error!("Unknown WEBTOON listing"))?;
		if page < 1 {
			return Err(error!("Invalid page"));
		}
		if page > 1 {
			return Ok(MangaPageResult::default());
		}
		let result = parse_search(&request(&path)?.html()?);
		if result.entries.is_empty() {
			return Err(error!("WEBTOON discovery unavailable"));
		}
		Ok(result)
	}
}
fn canvas_page_html(
	path: &str,
	page: u32,
	first: &mut Option<Document>,
	fetch: impl FnOnce(&str) -> Result<Document>,
) -> Result<Document> {
	if page == 1 {
		match first.take() {
			Some(html) => Ok(html),
			None => fetch(path),
		}
	} else {
		fetch(&format!("{path}&page={page}"))
	}
}

impl aidoku::Home for Webtoon {
	fn get_home(&self) -> Result<HomeLayout> {
		load_home(selected_language(), |path| Ok(request(path)?.html()?))
	}
}

fn load_home(language: &str, mut fetch: impl FnMut(&str) -> Result<Document>) -> Result<HomeLayout> {
	let sections = [
		("genre-sort-dramaMANA", "Drama: By Popularity"),
		("genre-sort-dramaLIKEIT", "Drama: By Likes"),
		("genre-sort-dramaUPDATE", "Drama: By Date"),
	];
	let mut layout = empty_home_layout();
	send_partial_result(&HomePartialResult::Layout(layout.clone()));

	let mut options = None;
	for (id, title) in sections {
		let Some(path) = discovery_path_for_language(id, language) else {
			continue;
		};
		let Ok(html) = fetch(&path) else {
			continue;
		};
		if options.is_none() {
			options = parse_discovery_options(language, &html);
		}
		let entries = parse_search(&html).entries;
		if entries.is_empty() {
			continue;
		}
		let component = discovery_component(id, title, entries);
		send_partial_result(&HomePartialResult::Component(component.clone()));
		if let Some(existing) = layout
			.components
			.iter_mut()
			.find(|existing| existing.title == component.title)
		{
			*existing = component;
		}
	}

	let (genres, _sorts) = options.unwrap_or_else(bundled_discovery_options);
	let component = browse_genres_component(&genres);
	send_partial_result(&HomePartialResult::Component(component.clone()));
	if let Some(existing) = layout
		.components
		.iter_mut()
		.find(|existing| existing.title == component.title)
	{
		*existing = component;
	}
	Ok(layout)
}

fn filtered_discovery_path(filters: &[FilterValue]) -> Result<String> {
	filtered_discovery_path_for_language(filters, selected_language())
}
fn filtered_discovery_path_for_language(filters: &[FilterValue], language: &str) -> Result<String> {
	let mut genre = "drama";
	let mut sort = "MANA";
	for filter in filters {
		match filter {
			FilterValue::Select { id, value } if id == "genre" => {
				if !valid_genre_slug(value) {
					return Err(error!("Unknown WEBTOON genre"));
				}
				genre = value.as_str();
			}
			FilterValue::Sort { id, index, .. } if id == "sort" => {
				if *index < 0 {
					return Err(error!("Unknown WEBTOON sort order"));
				}
				sort = SORTS
					.get(*index as usize)
					.map(|(key, _)| *key)
					.ok_or_else(|| error!("Unknown WEBTOON sort order"))?;
			}
			_ => {}
		}
	}
	Ok(format!("/{language}/genres/{genre}?sortOrder={sort}"))
}
fn search_scope(filters: &[FilterValue]) -> Result<&'static str> {
	let Some(value) = filters.iter().find_map(|filter| match filter {
		FilterValue::Select { id, value } if id == "scope" => Some(value.as_str()),
		_ => None,
	}) else {
		return Ok("all");
	};
	SEARCH_SCOPES
		.iter()
		.find(|(id, _)| *id == value)
		.map(|(id, _)| *id)
		.ok_or_else(|| error!("Unknown WEBTOON search scope"))
}
#[cfg(test)]
fn search_path(query: &str, scope: &str, page: i32) -> Result<String> {
	search_path_for_language(query, scope, page, "en")
}
fn search_path_for_language(query: &str, scope: &str, page: i32, language: &str) -> Result<String> {
	if page < 1 {
		return Err(error!("Invalid page"));
	}
	let query = encode_query(query);
	match scope {
		"all" if page == 1 => Ok(format!("/{language}/search?keyword={query}")),
		"all" => Ok(format!("/{language}/search?keyword={query}&page={page}")),
		"originals" | "canvas" => Ok(format!(
			"/{language}/search/{scope}?keyword={query}&page={page}"
		)),
		_ => Err(error!("Unknown WEBTOON search scope")),
	}
}
fn has_next_search_page(html: &Document, page: i32) -> bool {
	html.select(".list_pagination a.pagination[href*='page=']")
		.map(|links| {
			links.into_iter().any(|link| {
				link.attr("href")
					.and_then(|href| {
						parameter(&href, "page").and_then(|value| value.parse::<i32>().ok())
					})
					.is_some_and(|next| next > page)
			})
		})
		.unwrap_or(false)
}
fn has_search_next_page_for_scope(
	scope: &str,
	result: &MangaPageResult,
	html: &Document,
	page: i32,
) -> bool {
	if scope == "all" {
		// The combined search response omits pagination links, but accepts page=N.
		// A nonempty page is the only reliable signal that another request may succeed.
		!result.entries.is_empty()
	} else {
		has_next_search_page(html, page)
	}
}
impl DeepLinkHandler for Webtoon {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let Some(path) = official_path(&url) else {
			return Ok(None);
		};
		if parameter(&path, "episode_no").is_some() {
			return Ok(episode_deep_link(&path).map(|(manga_key, key)| {
				DeepLinkResult::Chapter { manga_key, key }
			}));
		}
		Ok(Some(DeepLinkResult::Manga { key: path }))
	}
}
aidoku::register_source!(
	Webtoon,
	ImageRequestProvider,
	ListingProvider,
	Home,
	DeepLinkHandler,
	DynamicFilters,
	DynamicListings,
	PageDescriptionProvider
);
#[cfg(test)]
mod tests;
