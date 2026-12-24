#![no_std]
use aidoku::{
	Chapter, CheckFilter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters,
	DynamicListings, Filter, FilterValue, HashMap, Home, HomeComponent, HomeComponentValue,
	HomeLayout, HomePartialResult, ImageRequestProvider, Link, Listing, ListingProvider, Manga, MangaPageResult,
	MangaStatus, MangaWithChapter, MigrationHandler, MultiSelectFilter, NotificationHandler, Page,
	PageContent, PageContext, PageDescriptionProvider, RangeFilter, Result, Source, TextFilter,
	UpdateStrategy, Viewer, WebLoginHandler,
	alloc::{String, Vec, string::ToString, vec},
	helpers::uri::QueryParameters,
	imports::{
		defaults::defaults_get,
		net::{Request, TimeUnit, set_rate_limit},
		std::send_partial_result,
	},
	prelude::*,
};

mod auth;
mod bookmarks;
mod chapters;
mod discovery;
mod helpers;
mod models;

use models::*;

const BASE_URL: &str = "https://asurascans.com";
const API_URL: &str = "https://api.asurascans.com/api";
const CHALLENGE: &str = "Open Asura source settings and tap Resolve Cloudflare. If already verified, reset verification first.";
const DENIED: &str = "Asura denied access (HTTP 403). Check access in Aidoku's web view.";
const LIMITED: &str = "Asura rate limit reached (HTTP 429). Please try again later.";

fn access_error(code: i32, mitigated: Option<&str>, title: Option<&str>) -> Option<&'static str> {
	if mitigated.is_some_and(|s| s.eq_ignore_ascii_case("challenge"))
		|| title.is_some_and(|s| s.trim().starts_with("Just a moment"))
	{
		Some(CHALLENGE)
	} else {
		match code {
			403 => Some(DENIED),
			429 => Some(LIMITED),
			_ => None,
		}
	}
}

// Log only fixed labels and numeric HTTP status. Never print request or response data.
fn outcome(code: i32, header: Option<&str>, title: Option<&str>) -> &'static str {
	match access_error(code, header, title) {
		Some(CHALLENGE) => "challenge",
		Some(DENIED) => "forbidden",
		Some(LIMITED) => "rate_limited",
		_ if code == 401 => "unauthorized",
		_ if (200..300).contains(&code) => "success",
		_ => "unexpected_status",
	}
}

fn api_json<T: serde::de::DeserializeOwned>(req: Request, stage: &'static str) -> Result<T> {
	let response = req.send().inspect_err(|_| aidoku::println!("[Asura27] api/{stage} transport_error"))?;
	let code = response.status_code();
	let header = response.get_header("cf-mitigated");
	let html = response.get_header("Content-Type").is_some_and(|s| s.to_ascii_lowercase().contains("text/html"));
	let title = if html {
		response.get_html().ok().and_then(|doc| doc.select_first("title").and_then(|el| el.text()))
	} else { None };
	let result = outcome(code, header.as_deref(), title.as_deref());
	let data = response.get_json_owned::<T>();
	if result != "success" || data.is_err() {
		aidoku::println!("[Asura27] api/{stage} http={code} result={result} decoded={}", data.is_ok());
	}
	if result != "success" {
		return Err(error!("Asura API request failed (HTTP {})", code));
	}
	data
}

fn checked_html(response: &aidoku::imports::net::Response, stage: &'static str, session: &'static str) -> Result<aidoku::imports::html::Document> {
	let code = response.status_code();
	let header = response.get_header("cf-mitigated");
	let html = response.get_html();
	let title = html.as_ref().ok().and_then(|doc| doc.select_first("title")).and_then(|el| el.text());
	let result = outcome(code, header.as_deref(), title.as_deref());
	if result != "success" || html.is_err() {
		aidoku::println!("[Asura27] web/{stage} http={code} result={result} session={session}");
	}
	if let Some(message) = access_error(code, header.as_deref(), title.as_deref()) {
		return Err(aidoku::imports::error::AidokuError::Message(message.into()));
	}
	if code >= 400 {
		return Err(error!("Asura returned HTTP {}", code));
	}
	Ok(html?)
}

fn reader_pages(props: &str) -> Option<Vec<Page>> {
	let json: serde_json::Value = serde_json::from_str(props).ok()?;
	let rows = json["pages"][1].as_array()?;
	if rows.is_empty() { return None; }
	rows.iter().enumerate().map(|(i, row)| {
		let url = row[1]["url"][1].as_str()?;
		is_trusted_image_url(url).then(|| numbered_reader_page(url.into(), i + 1))
	}).collect()
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn challenge_and_http_errors_are_distinct() {
	assert_eq!(access_error(403, None, Some("Just a moment...")), Some(CHALLENGE));
	assert_eq!(access_error(200, Some("challenge"), None), Some(CHALLENGE));
	assert_eq!(access_error(403, None, None), Some(DENIED));
	assert_eq!(access_error(429, None, None), Some(LIMITED));
	assert_eq!(access_error(200, None, Some("Chapter 1")), None);
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn reader_skips_unrelated_or_empty_islands() {
	let inputs = ["{}", r#"{"pages":[1,[]]}"#, r#"{"pages":[1,[[0,{"url":[0,"https://cdn.asurascans.com/1.jpg"]}]]]}"#];
	assert_eq!(inputs.iter().find_map(|s| reader_pages(s)).unwrap().len(), 1);
	assert!(reader_pages(r#"{"pages":[1,[[0,{}]]]}"#).is_none());
}

fn is_trusted_image_url(url: &str) -> bool {
	let Some(authority) = url.strip_prefix("https://") else {
		return false;
	};
	authority
		.split(['/', '?', '#'])
		.next()
		.is_some_and(|host| host == "cdn.asurascans.com")
}

fn numbered_reader_page(url: String, number: usize) -> Page {
	let mut context = PageContext::new();
	context.insert("page_number".into(), number.to_string());
	Page {
		content: PageContent::url_context(url, context),
		has_description: true,
		..Default::default()
	}
}

struct AsuraScans;

fn library_update_strategy(status: MangaStatus) -> UpdateStrategy {
	if status == MangaStatus::Completed {
		UpdateStrategy::Never
	} else {
		UpdateStrategy::Always
	}
}

fn browse_url(query: Option<&str>, page: i32, filters: &[FilterValue]) -> Result<String> {
	if page < 1 {
		return Err(error!("Invalid page"));
	}
	let mut qs = QueryParameters::new();
	qs.push("page", Some(&page.to_string()));
	if query.is_some() {
		qs.push("q", query);
	}

	for filter in filters {
		match filter {
			FilterValue::Sort {
				id,
				index,
				ascending,
			} => {
				qs.push(
					id,
					Some(match index {
						0 => "update",
						1 => "popular",
						2 => "rating",
						3 => "name",
						4 => "newest",
						_ => "update",
					}),
				);
				if *ascending {
					qs.push("order", Some("asc"));
				}
			}
			FilterValue::Select { id, value } => {
				if !value.is_empty() && !((id == "status" || id == "type") && value == "all") {
					qs.push(id, Some(value));
				}
			}
			FilterValue::MultiSelect { id, included, .. } => {
				qs.push(id, Some(&included.join(",")));
			}
			FilterValue::Range { id, from, .. } => {
				if let Some(value) = from.filter(|value| *value >= 0.0) {
					qs.push(id, Some(&value.to_string()));
				}
			}
			FilterValue::Text { id, value } => {
				if !value.trim().is_empty() && (id == "author" || id == "artist") {
					qs.push(id, Some(value.trim()));
				}
			}
			_ => continue,
		}
	}

	Ok(format!("{BASE_URL}/browse?{qs}"))
}

fn hide_bookmarked_requested(filters: &[FilterValue]) -> bool {
	filters.iter().any(|filter| {
		matches!(filter, FilterValue::Check { id, value: 1 } if id.as_str() == "hide_bookmarked")
	})
}

fn remove_bookmarked(entries: Vec<Manga>, bookmarked_slugs: &[String]) -> Vec<Manga> {
	entries
		.into_iter()
		.filter(|manga| !bookmarked_slugs.iter().any(|slug| slug == &manga.key))
		.collect()
}

impl Source for AsuraScans {
	fn new() -> Self {
		set_rate_limit(2, 2, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let hide_bookmarked = hide_bookmarked_requested(&filters);
		let url = browse_url(query.as_deref(), page, &filters)?;
		let html = site_html(&url, None, "search")?;

		let mut entries = html
			.select("#series-grid > .series-card")
			.map(|els| {
				els.filter_map(|el| {
					Some(Manga {
						key: el
							.select_first("a")?
							.attr("abs:href")
							.and_then(|url| helpers::get_manga_key(&url))?,
						title: el.select_first("h3")?.own_text()?,
						cover: el.select_first("img").and_then(|el| el.attr("abs:src")),
						..Default::default()
					})
				})
				.collect()
			})
			.unwrap_or_default();
		if hide_bookmarked {
			entries = remove_bookmarked(entries, &bookmarks::get_bookmarked_slugs()?);
		}

		let has_next_page = html
			.select_first("button[aria-label=\"Next page\"].cursor-pointer")
			.is_some();

		Ok(MangaPageResult {
			entries,
			has_next_page,
		})
	}

	fn get_manga_update(&self, manga: Manga, needs_details: bool, needs_chapters: bool) -> Result<Manga> {
		self.load_manga(manga, needs_details, needs_chapters, &mut ChapterAccess::default())
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		// Recheck the source before either reader endpoint: cached Chapter.locked
		// may be stale, and elapsed timers alone never grant premium access.
		let mut series = manga.clone();
		if let Some(slug) = chapter.url.as_deref()
			.and_then(|url| url.strip_prefix("https://asurascans.com/comics/"))
			.and_then(|path| path.split_once("/chapter/").map(|(slug, _)| slug))
			.filter(|slug| slug.rsplit_once('-').is_some_and(|(base, suffix)| {
				base == manga.key.as_str() && suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
			}))
		{
			series.key = slug.into();
		}
		let has_suffix = series.key != manga.key;
		let mut access = ChapterAccess { target: Some(&chapter.key), ..Default::default() };
		let current = match self.load_manga(series, false, true, &mut access) {
			Err(aidoku::imports::error::AidokuError::Message(message))
				if matches!(message.as_str(), CHALLENGE | DENIED | LIMITED) =>
					return Err(aidoku::imports::error::AidokuError::Message(message)),
			Err(_) if has_suffix => self.load_manga(manga.clone(), false, true, &mut access)?,
			result => result?,
		};
		let row = current.chapters.as_ref().and_then(|rows| rows.iter().find(|row| row.key == chapter.key));
		chapters::require_readable(row)?;
		let account = access.account.as_ref();
		let api_url = format!("{API_URL}/series/{}/chapters/{}", manga.key, chapter.key);
		let mut api_req = Request::get(api_url)?;
		if let Some(status) = account {
			api_req.set_header("Authorization", &format!("Bearer {}", status.access_token));
			api_req.set_header("Cookie", &format!(
				"access_token={}; refresh_token={}", status.access_token, status.refresh_token
			));
		}
		if let Ok(json) = api_json::<serde_json::Value>(api_req, "reader")
			&& let Some(pages) = api_pages(&json)
		{
			return Ok(pages);
		}
		aidoku::println!("[Asura27] api/reader unusable fallback=web/reader");
		let url = row.and_then(|row| row.url.as_deref()).ok_or_else(|| error!("Missing chapter URL"))?;
		let html = site_html(url, account, "reader")?;
		let pages = html.select("astro-island[props*=pages]")
			.and_then(|mut elements| elements.find_map(|el| reader_pages(&el.attr("props")?)));
		pages.ok_or_else(|| error!("Asura reader page did not contain usable page data"))
	}
}

// A reader checks only its requested chapter. A library update checks the entire list.
#[derive(Default)]
struct ChapterAccess<'a> {
	target: Option<&'a str>,
	subscribed: Option<bool>,
	account: Option<LoginStatus>,
}

impl ChapterAccess<'_> {
	fn parse(&mut self, row: &serde_json::Value, slug: &str, now: i64) -> Option<Chapter> {
		let guest = chapters::chapter_from_astro(row, slug, false, now)?;
		if !guest.locked || self.target.is_some_and(|key| key != guest.key) {
			return Some(guest);
		}
		// Refresh at most once, and only if a restricted row needs an entitlement check.
		if self.subscribed.is_none() {
			self.subscribed = Some(if self.target.is_some() {
				self.account = auth::get_login_status().ok().filter(|s| s.is_subscribed);
				self.account.is_some()
			} else {
				auth::is_subscribed()
			});
		}
		if self.subscribed == Some(true) {
			chapters::chapter_from_astro(row, slug, true, now)
		} else {
			Some(guest)
		}
	}
}

fn api_pages(json: &serde_json::Value) -> Option<Vec<Page>> {
	let rows = json["data"]["chapter"]["pages"].as_array()?;
	if rows.is_empty() { return None; }
	rows.iter().enumerate().map(|(i, obj)| {
		let url = obj.as_str().or_else(|| obj["url"].as_str()).or_else(|| obj["url"][1].as_str())?;
		is_trusted_image_url(url).then(|| numbered_reader_page(url.into(), i + 1))
	}).collect()
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn free_target_does_not_refresh_even_with_paid_neighbours() {
	let mut access = ChapterAccess { target: Some("1"), ..Default::default() };
	let paid = serde_json::json!([0, {"number":[0,2],"is_premium":[0,true],"published_at":[0,null]}]);
	let free = serde_json::json!([0, {"number":[0,1],"is_premium":[0,false],"published_at":[0,null]}]);
	assert!(access.parse(&paid, "example", 0).unwrap().locked);
	let chapter = access.parse(&free, "example", 0).unwrap();
	assert!(chapters::require_readable(Some(&chapter)).is_ok());
	assert!(access.subscribed.is_none() && access.account.is_none());
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn guest_cannot_open_restricted_or_unknown_chapters() {
	let mut access = ChapterAccess { target: Some("1"), subscribed: Some(false), account: None };
	for flag in [serde_json::json!(true), serde_json::Value::Null] {
		let row = serde_json::json!([0, {"number":[0,1],"is_premium":[0,flag],"published_at":[0,null]}]);
		let chapter = access.parse(&row, "example", 0).unwrap();
		assert!(chapters::require_readable(Some(&chapter)).is_err());
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn guest_api_pages_keep_sequence_and_labels() {
	let json = serde_json::json!({"data":{"chapter":{"pages":[
		"https://cdn.asurascans.com/a", {"url":"https://cdn.asurascans.com/b"},
		{"url":[0,"https://cdn.asurascans.com/c"]}
	]}}});
	let pages = api_pages(&json).unwrap();
	assert_eq!(pages.len(), 3);
	for (i, page) in pages.into_iter().enumerate() {
		let PageContent::Url(url, Some(context)) = page.content else { panic!() };
		assert_eq!(url, format!("https://cdn.asurascans.com/{}", ["a","b","c"][i]));
		assert_eq!(context.get("page_number"), Some(&(i + 1).to_string()));
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn invalid_guest_response_never_returns_partial_pages() {
	assert!(api_pages(&serde_json::json!({"data":{"chapter":{"pages":[]}}})).is_none());
	assert!(api_pages(&serde_json::json!({"data":{"chapter":{"pages":[
		"https://cdn.asurascans.com/a", {"url":"https://example.org/b"}
	]}}})).is_none());
	assert!(api_pages(&serde_json::json!({"error":"unauthorized"})).is_none());
}

fn apply_series(manga: &mut Manga, payload: &serde_json::Value) -> Result<()> {
	let series = payload["data"].get("series").or_else(|| payload.get("series"))
		.ok_or_else(|| error!("Missing Asura series details"))?;
	let text = |key: &str| series[key].as_str().map(str::trim).filter(|s| !s.is_empty());
	let title = text("title").ok_or_else(|| error!("Missing Asura series title"))?;
	manga.title = title.into();
	if let Some(cover) = text("cover").filter(|url| is_trusted_image_url(url)) {
		manga.cover = Some(cover.into());
	}
	let creator = |key: &str| text(key).filter(|s| *s != "_").map(|s| vec![s.into()]);
	manga.authors = creator("author");
	manga.artists = creator("artist");
	if let Some(description) = text("description")
		&& let Ok(doc) = aidoku::imports::html::Html::parse(description)
		&& let Some(body) = doc.select_first("body").and_then(|el| el.text())
	{
		manga.description = Some(body);
	}
	manga.url = Some(text("public_url")
		.and_then(|path| path.strip_prefix("/comics/"))
		.filter(|slug| !slug.is_empty() && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
		.map(helpers::get_manga_url)
		.unwrap_or_else(|| helpers::get_manga_url(&manga.key)));
	if let Some(genres) = series["genres"].as_array() {
		let tags: Vec<String> = genres.iter().filter_map(|g| g["name"].as_str().map(String::from)).collect();
		manga.content_rating = if tags.iter().any(|t| matches!(t.as_str(), "Adult" | "Ecchi")) {
			ContentRating::Suggestive
		} else {
			ContentRating::Safe
		};
		manga.tags = Some(tags);
	}
	manga.status = match text("status") {
		Some("ongoing") => MangaStatus::Ongoing,
		Some("hiatus") => MangaStatus::Hiatus,
		Some("completed") => MangaStatus::Completed,
		Some("dropped" | "cancelled" | "axed") => MangaStatus::Cancelled,
		_ => MangaStatus::Unknown,
	};
	manga.viewer = match text("type") {
		Some("mangatoon") => Viewer::RightToLeft,
		_ => Viewer::Webtoon,
	};
	manga.update_strategy = library_update_strategy(manga.status);
	Ok(())
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn wrapped_series_preserves_identity_and_maps_details() {
	let mut manga = Manga { key: "sample".into(), ..Default::default() };
	let payload = serde_json::json!({"data":{"series":{
		"title":"Sample", "artist":"_", "author":"Writer", "genres":[{"name":"Ecchi"}],
		"cover":"https://cdn.asurascans.com/sample.jpg", "status":"completed",
		"type":"mangatoon", "description":"<p>First &amp; second</p>", "public_url":"/comics/sample-12345678"
	}}});
	apply_series(&mut manga, &payload).unwrap();
	assert_eq!(manga.key, "sample");
	assert_eq!(manga.title, "Sample");
	assert_eq!(manga.url.as_deref(), Some("https://asurascans.com/comics/sample-12345678"));
	assert_eq!(manga.cover.as_deref(), Some("https://cdn.asurascans.com/sample.jpg"));
	assert_eq!(manga.description.as_deref(), Some("First & second"));
	assert_eq!(manga.authors.unwrap()[0], "Writer");
	assert!(manga.artists.is_none());
	assert_eq!(manga.tags.unwrap()[0], "Ecchi");
	assert!(matches!(manga.content_rating, ContentRating::Suggestive));
	assert!(matches!(manga.viewer, Viewer::RightToLeft));
	assert_eq!(manga.update_strategy, UpdateStrategy::Never);
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn bare_series_keeps_cover_and_uses_safe_url() {
	let mut manga = Manga { key: "sample".into(), cover: Some("existing".into()), ..Default::default() };
	let payload = serde_json::json!({"series":{
		"title":"Sample", "status":"ongoing", "public_url":"https://example.org/", "cover":"https://example.org/1"
	}});
	apply_series(&mut manga, &payload).unwrap();
	assert_eq!(manga.cover.as_deref(), Some("existing"));
	assert_eq!(manga.url.as_deref(), Some("https://asurascans.com/comics/sample"));
	assert!(matches!(manga.status, MangaStatus::Ongoing));
	assert!(matches!(manga.viewer, Viewer::Webtoon));
	assert_eq!(manga.update_strategy, UpdateStrategy::Always);
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn bad_series_response_leaves_existing_details_untouched() {
	let mut manga = Manga { title: "Existing".into(), ..Default::default() };
	for payload in [serde_json::json!({"data":null}), serde_json::json!({"series":{"title":" "}})] {
		assert!(apply_series(&mut manga, &payload).is_err());
		assert_eq!(manga.title, "Existing");
	}
}

impl AsuraScans {
	fn load_manga(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
		access: &mut ChapterAccess,
	) -> Result<Manga> {
		let url = helpers::get_manga_url(&manga.key);
		// Metadata failures must not discard a usable list or delay a reader-only request.
		if needs_details {
			let endpoint = format!("{API_URL}/series/{}", manga.key);
			let details = Request::get(endpoint).map_err(aidoku::imports::error::AidokuError::from)
				.and_then(|req| api_json::<serde_json::Value>(req, "series"))
				.and_then(|payload| apply_series(&mut manga, &payload));
			if let Err(err) = details {
				if !needs_chapters { return Err(err); }
				aidoku::println!("[Asura27] api/series unavailable; keeping existing details");
			}
		}
		if !needs_chapters { return Ok(manga); }
		{
			let endpoint = format!("{API_URL}/series/{}/chapters", manga.key);
			if let Ok(payload) = api_json::<serde_json::Value>(Request::get(endpoint)?, "chapters")
				&& let Some(rows) = payload["data"].as_array()
			{
				let now = aidoku::imports::std::current_date();
				let show_locked = defaults_get::<bool>("showLocked").unwrap_or(true);
				let chapters: Vec<_> = rows.iter().filter_map(|row| {
					let wrapped = serde_json::json!([0, {
						"number": [0, row["number"]], "title": [0, row["title"]],
						"published_at": [0, row["published_at"]], "is_premium": [0, row["is_premium"]],
						"early_access_until": [0, row["early_access_until"]]
					}]);
					access.parse(&wrapped, &manga.key, now)
				}).collect();
				if chapters.len() == rows.len() {
					manga.chapters = Some(chapters.into_iter().filter(|ch| show_locked || !ch.locked)
						.map(|ch| chapters::with_series_thumbnail(ch, &manga.cover)).collect());
					return Ok(manga);
				}
			}
		}
		// The HTML series page is only a fallback for missing chapter metadata.
		aidoku::println!("[Asura27] api/chapters unusable fallback=web/series");
		let html = site_html(&url, None, "series")?;
		{
			let json = html.select("astro-island[props*=chapters]")
				.and_then(|elements| elements.filter_map(|el| {
					let props = el.attr("props")?;
					let value: serde_json::Value = serde_json::from_str(&props).ok()?;
					value["chapters"][1].is_array().then_some(value)
				}).next())
				.ok_or_else(|| error!("Asura series page did not contain a chapter list"))?;
			let public_props = html.select_first("astro-island[props*=publicUrl]").and_then(|el| el.attr("props")).and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
			let public_slug = public_props.as_ref().and_then(|props| props["publicUrl"][1].as_str()).and_then(|path| path.strip_prefix("/comics/")).filter(|slug| !slug.is_empty() && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).unwrap_or(&manga.key);
			let chapters_arr = json["chapters"][1]
				.as_array()
				.ok_or_else(|| error!("Missing chapters"))?;

			let skip_locked = !defaults_get::<bool>("showLocked").unwrap_or(true);

			let now = aidoku::imports::std::current_date();
			manga.chapters = Some(
				chapters_arr
					.iter()
					.filter_map(|row| {
						access.parse(row, public_slug, now)
					})
					.filter(|chapter| !skip_locked || !chapter.locked)
					.map(|chapter| chapters::with_series_thumbnail(chapter, &manga.cover))
					.collect(),
			);
		}
		manga.update_strategy = library_update_strategy(manga.status);

		Ok(manga)
	}
}

impl PageDescriptionProvider for AsuraScans {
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

fn parse_browse_genres(props: &str) -> Result<Vec<(String, String)>> {
	let props = serde_json::from_str::<serde_json::Value>(&props)?;
	let rows = props["availableGenres"][1]
		.as_array()
		.ok_or_else(|| error!("Browse genres unavailable"))?;
	let genres = rows
		.iter()
		.filter_map(|row| {
			let row = &row[1];
			Some((
				row["name"][1].as_str()?.into(),
				row["slug"][1].as_str()?.into(),
			))
		})
		.collect::<Vec<_>>();
	if genres.is_empty() {
		return Err(error!("Browse genres unavailable"));
	}
	Ok(genres)
}

fn browse_genres() -> Result<Vec<(String, String)>> {
	let html = site_html(&format!("{BASE_URL}/browse"), None, "filters")?;
	let props = html
		.select_first("astro-island[component-url*=BrowseFilters]")
		.and_then(|el| el.attr("props"))
		.ok_or_else(|| error!("Browse filters unavailable"))?;
	parse_browse_genres(&props)
}

fn dynamic_search_filters(genres: Vec<(String, String)>) -> Vec<Filter> {
	let mut genre = MultiSelectFilter::default();
	genre.id = "genres".into();
	genre.title = Some("Genres".into());
	genre.is_genre = true;
	genre.uses_tag_style = true;
	genre.can_exclude = false;
	genre.options = genres.iter().map(|(name, _)| name.clone().into()).collect();
	genre.ids = Some(genres.into_iter().map(|(_, slug)| slug.into()).collect());

	let mut author = TextFilter::default();
	author.id = "author".into();
	author.title = Some("Creator".into());
	author.placeholder = Some("Search creator".into());

	let mut artist = TextFilter::default();
	artist.id = "artist".into();
	artist.title = Some("Artist".into());
	artist.placeholder = Some("Search artist".into());

	let mut chapters = RangeFilter::default();
	chapters.id = "min_chapters".into();
	chapters.title = Some("Minimum Chapters".into());
	chapters.min = Some(0.0);

	let mut filters = vec![author.into(), artist.into(), chapters.into()];
	if !genre.options.is_empty() {
		filters.insert(0, genre.into());
	}
	filters
}

fn with_bookmark_filter(mut filters: Vec<Filter>, logged_in: bool) -> Vec<Filter> {
	if logged_in {
		let mut hide_bookmarked = CheckFilter::default();
		hide_bookmarked.id = "hide_bookmarked".into();
		hide_bookmarked.title = Some("Hide Bookmarked".into());
		hide_bookmarked.name = Some("Hide Bookmarked".into());
		hide_bookmarked.default = Some(false);
		filters.push(hide_bookmarked.into());
	}
	filters
}

impl Home for AsuraScans {
	fn get_home(&self) -> Result<HomeLayout> {
		let html = site_html(BASE_URL, None, "home")?;

		let mut components = Vec::new();

		if let Some(trending_today) =
			html.select_first("astro-island[opts*=TrendingSection] > section")
		{
			let title = trending_today
				.select_first("h2")
				.and_then(|el| el.text())
				.unwrap_or("Trending Comics".into());
			let entries: Vec<Link> = trending_today
				.select("div.embla-trending > div > div > a")
				.map(|els| {
					els.filter_map(|el| {
						let key = helpers::get_manga_key(&el.attr("abs:href")?)?;
						Some(
							Manga {
								key,
								title: el.select_first("span.block")?.text()?,
								cover: el.select_first("img").and_then(|img| img.attr("abs:src")),
								..Default::default()
							}
							.into(),
						)
					})
					.collect()
				})
				.unwrap_or_default();
			if !entries.is_empty() {
				components.push(HomeComponent {
					title: Some(title),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries,
						listing: None,
					},
				});
			}
		}

		if let Some(latest_updates) =
			html.select_first("astro-island[opts*=LatestUpdates] > section")
		{
			let title = latest_updates
				.select_first("h2")
				.and_then(|el| el.text())
				.unwrap_or("Latest Updates".into());
			let entries: Vec<MangaWithChapter> = latest_updates
				.select("div.grid > div.grid")
				.map(|els| {
					els.filter_map(|el| {
						let link = el.select_first("a.font-bold")?;
						let chapter_link = el.select_first("div.flex > div > a.group.grid")?;
						let manga_key = helpers::get_manga_key(&link.attr("abs:href")?)?;
						let chapter_key =
							helpers::get_chapter_key(&chapter_link.attr("abs:href")?)?;
						let chapter_number = chapter_link
							.select_first("span.font-medium")?
							.text()?
							.strip_prefix("Chapter")?
							.trim()
							.parse()
							.ok();
						Some(MangaWithChapter {
							manga: Manga {
								key: manga_key,
								title: link.text()?,
								cover: el.select_first("img").and_then(|img| img.attr("abs:src")),
								..Default::default()
							},
							chapter: Chapter {
								key: chapter_key,
								chapter_number,
								..Default::default()
							},
						})
					})
					.collect()
				})
				.unwrap_or_default();
			if !entries.is_empty() {
				components.push(HomeComponent {
					title: Some(title),
					subtitle: None,
					value: HomeComponentValue::MangaChapterList {
						page_size: None,
						entries,
						listing: None,
					},
				});
			}
		}

		// The initial site feed should not wait for optional ranking endpoints.
		if !components.is_empty() {
			send_partial_result(&HomePartialResult::Layout(HomeLayout {
				components: components.clone(),
			}));
		}
		append_home_rankings(&mut components, |urls| {
			let (slots, requests): (Vec<_>, Vec<_>) = urls
				.iter()
				.enumerate()
				.filter_map(|(slot, url)| Some((slot, Request::get(url).ok()?)))
				.unzip();
			let mut payloads = (0..urls.len()).map(|_| None).collect::<Vec<_>>();
			if !requests.is_empty() {
				for (slot, response) in slots.into_iter().zip(Request::send_all(requests)) {
					payloads[slot] = response.ok().and_then(|response| response.get_string().ok());
				}
			}
			payloads
		});
		Ok(HomeLayout { components })
	}
}

fn append_home_rankings(
	components: &mut Vec<HomeComponent>,
	mut fetch: impl FnMut(&[String]) -> Vec<Option<String>>,
) {
	let rankings = [
		("popular-today", "Popular Today"),
		("popular-week", "Popular This Week"),
		("popular-month", "Popular This Month"),
		("popular-all", "Popular All Time"),
	];
	// Keep batches bounded and preserve each period's response slot.
	for batch in rankings.chunks(2) {
		let (metadata, urls): (Vec<_>, Vec<_>) = batch
			.iter()
			.filter_map(|&(id, title)| {
				let path = discovery::popularity_path(id)?;
				Some(((id, title), format!("{API_URL}{path}")))
			})
			.unzip();
		for ((id, title), json) in metadata.into_iter().zip(fetch(&urls)) {
			let Some(json) = json else { continue };
			let Ok(result) = discovery::parse_popularity(&json) else { continue };
			if result.entries.is_empty() {
				continue;
			}
			components.push(HomeComponent {
				title: Some(title.into()),
				subtitle: None,
				value: HomeComponentValue::Scroller {
					entries: result.entries.into_iter().map(Into::into).collect(),
					listing: Some(Listing {
						id: id.into(),
						name: title.into(),
						..Default::default()
					}),
				},
			});
		}
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn home_batches_popularity_without_mislabeling_failed_periods() {
	let mut components = Vec::new();
	let mut calls = Vec::new();
	append_home_rankings(&mut components, |urls| {
		calls.push(urls.to_vec());
		urls.iter().map(|url| {
			if url.contains("/week?") {
				None
			} else {
				Some(include_str!("../fixtures/popular-day.json").into())
			}
		}).collect()
	});
	assert_eq!(calls.len(), 2);
	assert!(calls.iter().all(|batch| batch.len() == 2));
	assert_eq!(
		components.iter().filter_map(|c| c.title.as_deref()).collect::<Vec<_>>(),
		["Popular Today", "Popular This Month", "Popular All Time"]
	);
}

impl DeepLinkHandler for AsuraScans {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !helpers::is_asura_url(&url) {
			return Ok(None);
		}
		let Some(manga_key) = helpers::get_manga_key(&url) else {
			return Ok(None);
		};

		if let Some(chapter_key) = helpers::get_chapter_key(&url) {
			Ok(Some(DeepLinkResult::Chapter {
				manga_key,
				key: chapter_key,
			}))
		} else {
			Ok(Some(DeepLinkResult::Manga { key: manga_key }))
		}
	}
}

impl MigrationHandler for AsuraScans {
	fn handle_manga_migration(&self, key: String) -> Result<String> {
		// v12: asuracomic.net -> asurascans.com, trailing '-' removed from ids
		Ok(key.strip_suffix("-").map(Into::into).unwrap_or(key))
	}

	fn handle_chapter_migration(&self, _manga_key: String, chapter_key: String) -> Result<String> {
		Ok(chapter_key) // no change
	}
}

impl ListingProvider for AsuraScans {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if page < 1 {
			bail!("Invalid page");
		}
		if let Some(path) = discovery::popularity_path(&listing.id) {
			if page > 1 {
				return Ok(MangaPageResult {
					entries: Vec::new(),
					has_next_page: false,
				});
			}
			let json = Request::get(format!("{API_URL}{path}"))?.string()?;
			return discovery::parse_popularity(&json);
		}
		match listing.id.as_str() {
			"Ranking" => {
				let html = site_html(&format!("{BASE_URL}/series-ranking"), None, "ranking")?;
				let entries = html
					.select(".comics-ranking-list > a")
					.map(|els| {
						els.filter_map(|el| {
							// the ranking page doesn't have extra ids appended to the slug
							let key = el.attr("abs:href").and_then(|url| {
								url.split('/')
									.skip_while(|segment| *segment != "comics")
									.nth(1)
									.map(Into::into)
							})?;
							Some(Manga {
								key,
								title: el.select_first(".flex-1 > .text-sm")?.own_text()?,
								cover: el.select_first("img").and_then(|el| el.attr("abs:src")),
								..Default::default()
							})
						})
						.collect()
					})
					.unwrap_or_default();
				Ok(MangaPageResult {
					entries,
					has_next_page: false,
				})
			}
			"Bookmarks" => {
				let offset = 20 * (page - 1);
				let token = auth::get_access_token()?;
				let url = format!(
					"{API_URL}/me/bookmarks?sort=updated&order=desc&limit=20&offset={offset}",
				);
				let json: BookmarkResponse = Request::get(url)?
					.header("Authorization", &format!("Bearer {token}"))
					.json_owned()?;
				let has_next_page = json.has_next_page(offset);
				let entries = json.data.into_iter().map(Into::into).collect();
				Ok(MangaPageResult {
					entries,
					has_next_page,
				})
			}
			_ => bail!("Invalid listing"),
		}
	}
}

impl DynamicFilters for AsuraScans {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(with_bookmark_filter(
			dynamic_search_filters(browse_genres().unwrap_or_default()),
			auth::is_logged_in(),
		))
	}
}

impl DynamicListings for AsuraScans {
	fn get_dynamic_listings(&self) -> Result<Vec<Listing>> {
		if !auth::is_logged_in() {
			return Ok(Vec::new());
		}
		Ok(vec![Listing {
			id: "Bookmarks".into(),
			name: "Bookmarks".into(),
			..Default::default()
		}])
	}
}

const VERIFY_KEY: &str = "cloudflare";

fn verification_cookie(cookies: &HashMap<String, String>) -> Option<&str> {
	cookies.get("cf_clearance").map(String::as_str).filter(|s| {
		!s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b';' | b',' | b'"' | b'\\'))
	})
}

fn site_url(url: &str) -> bool {
	url == BASE_URL || url.starts_with("https://asurascans.com/")
}

fn session_state(verified: bool, saved: Option<&HashMap<String, String>>) -> (&'static str, Option<&str>) {
	if !verified { return ("not_verified", None); }
	let Some(map) = saved else { return ("storage_missing", None) };
	match verification_cookie(map) {
		Some(value) => ("attached", Some(value)),
		None if map.contains_key("cf_clearance") => ("invalid", None),
		None => ("missing", None),
	}
}

fn site_html(url: &str, account: Option<&LoginStatus>, stage: &'static str) -> Result<aidoku::imports::html::Document> {
	if !site_url(url) {
		return Err(error!("Unexpected Asura website URL"));
	}
	let mut req = Request::get(url)?;
	let mut cookies = Vec::new();
	if let Some(status) = account {
		req.set_header("Authorization", &format!("Bearer {}", status.access_token));
		cookies.push(format!("access_token={}; refresh_token={}", status.access_token, status.refresh_token));
	}
	// Aidoku updates the web sheet's cookie map even before the user finishes verification.
	let verified = defaults_get::<String>(VERIFY_KEY).is_some();
	let saved = verified.then(|| aidoku::imports::defaults::defaults_get_map(VERIFY_KEY)).flatten();
	let (session, value) = session_state(verified, saved.as_ref());
	if let Some(value) = value {
		cookies.push(format!("cf_clearance={value}"));
	}
	if !cookies.is_empty() {
		req.set_header("Cookie", &cookies.join("; "));
	}
	let response = req.send().inspect_err(|_| aidoku::println!("[Asura27] web/{stage} transport_error"))?;
	checked_html(&response, stage, session)
}

impl WebLoginHandler for AsuraScans {
	fn handle_web_login(&self, key: String, cookies: HashMap<String, String>) -> Result<bool> {
		match key.as_str() {
			VERIFY_KEY => {
				Ok(verification_cookie(&cookies).is_some())
			},
			"login" => auth::handle_login(cookies),
			_ => Ok(false),
		}
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn session_diagnostics_cover_incomplete_storage() {
	let mut map = HashMap::new();
	assert_eq!(session_state(true, None), ("storage_missing", None));
	assert_eq!(session_state(true, Some(&map)), ("missing", None));
	map.insert("cf_clearance".into(), "".into());
	assert_eq!(session_state(true, Some(&map)), ("invalid", None));
	map.insert("cf_clearance".into(), "fixture".into());
	assert_eq!(session_state(false, Some(&map)), ("not_verified", None));
	assert_eq!(session_state(true, Some(&map)), ("attached", Some("fixture")));
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn diagnostics_do_not_echo_response_text() {
	assert_eq!(outcome(200, Some("private"), Some("private")), "success");
	assert_eq!(outcome(200, None, Some("Just a moment...")), "challenge");
	assert_eq!(outcome(403, Some("challenge"), None), "challenge");
	assert_eq!(outcome(403, None, None), "forbidden");
	assert_eq!(outcome(401, None, None), "unauthorized");
	assert_eq!(outcome(429, None, None), "rate_limited");
	assert_eq!(outcome(500, None, None), "unexpected_status");
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn verification_is_separate_from_account_login() {
	let mut cookies = HashMap::new();
	cookies.insert("access_token".into(), "fixture".into());
	assert!(!AsuraScans.handle_web_login(VERIFY_KEY.into(), cookies.clone()).unwrap());
	cookies.insert("cf_clearance".into(), "fixture-123".into());
	assert!(AsuraScans.handle_web_login(VERIFY_KEY.into(), cookies.clone()).unwrap());
	assert!(!AsuraScans.handle_web_login("unknown".into(), cookies).unwrap());
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn verification_rejects_empty_or_malformed_values() {
	let mut cookies = HashMap::new();
	for value in ["", " ", "a;b", "a\r\nb"] {
		cookies.insert("cf_clearance".into(), value.into());
		assert!(verification_cookie(&cookies).is_none());
	}
}

#[cfg(test)]
#[aidoku_test::aidoku_test]
fn verification_is_scoped_to_the_website() {
	assert!(site_url(BASE_URL));
	assert!(site_url("https://asurascans.com/comics/example/chapter/1"));
	for url in [API_URL, "https://cdn.asurascans.com/", "https://asurascans.com.example/", "http://asurascans.com/"] {
		assert!(!site_url(url));
	}
}

impl NotificationHandler for AsuraScans {
	fn handle_notification(&self, notification: String) {
		if notification != "login" {
			return;
		}
		let is_logged_in = defaults_get::<String>("login").is_some();
		if !is_logged_in {
			auth::logout();
		}
	}
}

impl ImageRequestProvider for AsuraScans {
	fn get_image_request(
		&self,
		url: String,
		_context: Option<aidoku::PageContext>,
	) -> Result<Request> {
		if !is_trusted_image_url(&url) {
			return Err(error!("Unsupported Asura Scans image host"));
		}
		let referer = format!("{BASE_URL}/");
		Ok(Request::get(url)?.header("Referer", referer.as_str()))
	}
}

register_source!(
	AsuraScans,
	Home,
	DeepLinkHandler,
	MigrationHandler,
	ListingProvider,
	DynamicFilters,
	DynamicListings,
	WebLoginHandler,
	NotificationHandler,
	ImageRequestProvider,
	PageDescriptionProvider
);

#[cfg(test)]
mod filter_tests {
	use super::*;
	use aidoku::alloc::vec;
	use aidoku::{FilterKind, FilterValue, MigrationHandler};
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn breaking_change_migration_is_enabled_for_the_historical_key_change() {
		let config: serde_json::Value =
			serde_json::from_str(include_str!("../res/source.json")).unwrap();
		assert!(config["info"]["version"].as_u64().unwrap() >= 12);
		assert_eq!(config["config"]["breakingChangeVersion"], 12);

		let source = AsuraScans;
		assert_eq!(
			source
				.handle_manga_migration("legacy-series-".into())
				.unwrap(),
			"legacy-series"
		);
		assert_eq!(
			source
				.handle_manga_migration("current-series".into())
				.unwrap(),
			"current-series"
		);
		assert_eq!(
			source
				.handle_chapter_migration("series".into(), "12.5".into())
				.unwrap(),
			"12.5"
		);
	}

	#[aidoku_test]
	fn reader_page_descriptions_follow_both_supported_page_contexts() {
		use aidoku::PageDescriptionProvider;
		let source = AsuraScans;
		let first = numbered_reader_page("https://cdn.asurascans.com/chapter/1.jpg".into(), 1);
		let ninth = numbered_reader_page("https://cdn.asurascans.com/chapter/9.jpg".into(), 9);
		assert!(first.has_description && ninth.has_description);
		assert_eq!(source.get_page_description(first).unwrap(), "Page 1");
		assert_eq!(source.get_page_description(ninth).unwrap(), "Page 9");
		assert!(source.get_page_description(Page::default()).is_err());
	}

	#[aidoku_test]
	fn browse_props_decode_current_genre_names_and_slugs() {
		let props = r#"{"availableGenres":[1,[[0,{"id":[0,1],"name":[0,"Action"],"slug":[0,"action"]}],[0,{"id":[0,4],"name":[0,"Adventure"],"slug":[0,"adventure"]}]]]}"#;
		assert_eq!(
			parse_browse_genres(props).unwrap(),
			vec![
				("Action".into(), "action".into()),
				("Adventure".into(), "adventure".into())
			]
		);
		assert!(parse_browse_genres("{}").is_err());
	}

	#[aidoku_test]
	fn browse_filters_cover_site_facets_and_map_values_to_query_parameters() {
		let filters = dynamic_search_filters(vec![("Action".into(), "action".into())]);
		assert_eq!(filters.len(), 4);
		assert_eq!(filters[0].id.as_ref(), "genres");
		assert_eq!(filters[1].id.as_ref(), "author");
		assert_eq!(filters[2].id.as_ref(), "artist");
		assert_eq!(filters[3].id.as_ref(), "min_chapters");
		match &filters[0].kind {
			FilterKind::MultiSelect { options, ids, .. } => {
				assert_eq!(options[0].as_ref(), "Action");
				assert_eq!(ids.as_ref().unwrap()[0].as_ref(), "action");
			}
			_ => panic!("Genres should be a multi-select filter"),
		}
		assert_eq!(dynamic_search_filters(vec![]).len(), 3);

		let values = vec![
			FilterValue::Sort {
				id: "sort".into(),
				index: 2,
				ascending: true,
			},
			FilterValue::Select {
				id: "status".into(),
				value: "ongoing".into(),
			},
			FilterValue::Select {
				id: "type".into(),
				value: "all".into(),
			},
			FilterValue::MultiSelect {
				id: "genres".into(),
				included: vec!["action".into(), "fantasy".into()],
				excluded: vec![],
			},
			FilterValue::Range {
				id: "min_chapters".into(),
				from: Some(10.0),
				to: None,
			},
			FilterValue::Text {
				id: "author".into(),
				value: "Daum".into(),
			},
			FilterValue::Text {
				id: "artist".into(),
				value: "Studio".into(),
			},
			FilterValue::Check {
				id: "hide_bookmarked".into(),
				value: 1,
			},
		];
		assert!(hide_bookmarked_requested(&values));
		let url = browse_url(Some("dragon"), 2, &values).unwrap();
		assert!(url.starts_with("https://asurascans.com/browse?page=2&q=dragon"));
		assert!(url.contains("sort=rating&order=asc"));
		assert!(url.contains("status=ongoing"));
		assert!(url.contains("genres=action%2Cfantasy"));
		assert!(url.contains("min_chapters=10"));
		assert!(url.contains("author=Daum"));
		assert!(url.contains("artist=Studio"));
		assert!(!url.contains("type=all"));
		assert!(!url.contains("hide_bookmarked"));
		assert!(browse_url(None, 0, &[]).is_err());
	}

	#[aidoku_test]
	fn hide_bookmarked_filter_matches_series_slugs_without_reordering_results() {
		let entries = vec![
			Manga {
				key: "dragon-1".into(),
				title: "Dragon".into(),
				..Default::default()
			},
			Manga {
				key: "moon-2".into(),
				title: "Moon".into(),
				..Default::default()
			},
			Manga {
				key: "star-3".into(),
				title: "Star".into(),
				..Default::default()
			},
		];
		let visible = remove_bookmarked(entries, &["moon-2".into()]);
		assert_eq!(
			visible
				.iter()
				.map(|manga| manga.key.as_str())
				.collect::<Vec<_>>(),
			["dragon-1", "star-3"]
		);
		assert!(!hide_bookmarked_requested(&[FilterValue::Check {
			id: "hide_bookmarked".into(),
			value: 0
		}]));
	}

	#[aidoku_test]
	fn logged_in_dynamic_filters_include_hide_bookmarked_check() {
		let filters = dynamic_search_filters(vec![]);
		let filters = with_bookmark_filter(filters, true);
		assert_eq!(filters.len(), 4);
		assert_eq!(filters.last().unwrap().id.as_ref(), "hide_bookmarked");
		match &filters.last().unwrap().kind {
			FilterKind::Check {
				default,
				can_exclude,
				..
			} => {
				assert_eq!(*default, Some(false));
				assert!(!can_exclude);
			}
			_ => panic!("Hide Bookmarked should be a boolean check"),
		}
		assert_eq!(
			with_bookmark_filter(dynamic_search_filters(vec![]), false).len(),
			3
		);
	}

	#[aidoku_test]
	fn completed_manga_skip_library_refresh_but_active_statuses_keep_refreshing() {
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
	fn image_requests_allow_only_the_official_https_cdn_host() {
		assert!(is_trusted_image_url(
			"https://cdn.asurascans.com/asura-images/covers/series.webp"
		));
		for url in [
			"http://cdn.asurascans.com/asura-images/covers/series.webp",
			"https://cdn.asurascans.com.evil.example/asura-images/covers/series.webp",
			"https://evil.example/asura-images/covers/series.webp",
			"https://api.asurascans.com/asura-images/covers/series.webp",
		] {
			assert!(!is_trusted_image_url(url), "{url}");
		}
	}
}
