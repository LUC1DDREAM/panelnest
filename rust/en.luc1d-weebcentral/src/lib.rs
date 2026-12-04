#![no_std]
use aidoku::{
	AidokuError, Chapter, CheckFilter, ContentRating, DeepLinkHandler, DeepLinkResult,
	DynamicFilters, DynamicListings, Filter, FilterValue, Home, HomeComponent, HomeLayout,
	ImageRequestProvider, Listing, ListingProvider, Manga, MangaPageResult, MangaStatus,
	MangaWithChapter, MultiSelectFilter, Page, PageContent, PageContext, PageDescriptionProvider,
	Result, SortFilter, SortFilterDefault, Source, TextFilter, UpdateStrategy, Viewer,
	alloc::{
		String, Vec,
		borrow::{Cow, ToOwned},
		string::ToString,
		vec,
	},
	imports::{
		html::{Document, Element},
		net::{Request, TimeUnit, set_rate_limit},
		std::{current_date, send_partial_result},
	},
	prelude::*,
};

#[path = "../../common/cache.rs"]
mod cache;
mod filter;
mod helper;
mod model;
#[cfg(test)]
mod tests;

const BASE_URL: &str = "https://weebcentral.com";
const REFERER: &str = "https://weebcentral.com/";
const FETCH_LIMIT: i32 = 32;

#[derive(Default)]
struct WeebCentral {
	pages: cache::Cache<Vec<cache::CachedPage>>,
}

fn library_update_strategy(status: MangaStatus) -> UpdateStrategy {
	if status == MangaStatus::Completed {
		UpdateStrategy::Never
	} else {
		UpdateStrategy::Always
	}
}

fn with_series_thumbnail(mut chapter: Chapter, cover: &Option<String>) -> Chapter {
	chapter.thumbnail = cover.clone();
	chapter.language = Some("en".into());
	chapter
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

fn parse_reader_pages(html: &Document) -> Vec<Page> {
	let mut pages = Vec::new();
	let selector = if html.select_first("#chapter-images").is_some() {
		"#chapter-images > img"
	} else {
		"section[x-data*=scroll] > img"
	};
	if let Some(elements) = html.select(selector) {
		for element in elements {
			let Some(page_url) = element.attr("abs:src") else {
				continue;
			};
			let Some(host) = page_url
				.strip_prefix("https://")
				.and_then(|url| url.split(['/', '?', '#']).next())
			else {
				continue;
			};
			if !matches!(host, "scans.lastation.us" | "temp.compsci88.com") {
				continue;
			}
			pages.push(numbered_reader_page(page_url, pages.len() + 1));
		}
	}
	pages
}

fn number_after_label(title: &str, labels: &[&str]) -> Option<f32> {
	let lower = title.to_ascii_lowercase();
	labels.iter().find_map(|label| {
		let start = lower.find(label)? + label.len();
		let value = title.get(start..)?.trim_start();
		let end = value
			.char_indices()
			.take_while(|(_, character)| character.is_ascii_digit() || *character == '.')
			.map(|(index, character)| index + character.len_utf8())
			.last()?;
		value.get(..end)?.parse::<f32>().ok()
	})
}

fn chapter_metadata(title: Option<String>) -> (Option<String>, Option<f32>, Option<f32>) {
	let Some(label) = title else {
		return (None, None, None);
	};
	let lower = label.to_ascii_lowercase();
	let has_volume = lower.contains("volume") || lower.contains("vol.") || lower.contains("vol ");
	let has_chapter = lower.contains("chapter") || lower.contains("ch.") || lower.contains("ch ");
	let volume_number = number_after_label(&label, &["volume ", "vol. ", "vol "]);
	let chapter_number = number_after_label(&label, &["chapter ", "ch. ", "ch "]);
	let trailing_number = label
		.rsplit(' ')
		.next()
		.and_then(|number| number.parse::<f32>().ok());

	match (has_volume, has_chapter) {
		(_, true) => (None, chapter_number.or(trailing_number), volume_number),
		(true, false) => (None, None, volume_number.or(trailing_number)),
		(false, false) => (Some(label), trailing_number, None),
	}
}

const SEARCH_GENRES: [&str; 38] = [
	"Action",
	"Adult",
	"Adventure",
	"Comedy",
	"Doujinshi",
	"Drama",
	"Ecchi",
	"Fantasy",
	"Gender Bender",
	"Harem",
	"Hentai",
	"Historical",
	"Horror",
	"Isekai",
	"Josei",
	"Lolicon",
	"Martial Arts",
	"Mature",
	"Mecha",
	"Mystery",
	"Psychological",
	"Romance",
	"School Life",
	"Sci-fi",
	"Seinen",
	"Shotacon",
	"Shoujo",
	"Shoujo Ai",
	"Shounen",
	"Shounen Ai",
	"Slice of Life",
	"Smut",
	"Sports",
	"Supernatural",
	"Tragedy",
	"Yaoi",
	"Yuri",
	"Other",
];

fn search_filters() -> Vec<Filter> {
	let sort_options = [
		"Best Match",
		"Alphabet",
		"Popularity",
		"Subscribers",
		"Recently Added",
		"Latest Updates",
	];
	let mut sort = SortFilter::default();
	sort.id = Cow::Borrowed("sort");
	sort.title = Some(Cow::Borrowed("Sort"));
	sort.can_ascend = true;
	sort.options = sort_options
		.iter()
		.map(|value| Cow::Borrowed(*value))
		.collect();
	sort.default = Some(SortFilterDefault {
		index: 0,
		ascending: false,
	});

	let mut genres = MultiSelectFilter::default();
	genres.id = Cow::Borrowed("genre");
	genres.title = Some(Cow::Borrowed("Tags"));
	genres.is_genre = true;
	genres.can_exclude = true;
	genres.uses_tag_style = true;
	genres.options = SEARCH_GENRES
		.iter()
		.map(|value| Cow::Borrowed(*value))
		.collect();

	let mut status = MultiSelectFilter::default();
	status.id = Cow::Borrowed("status");
	status.title = Some(Cow::Borrowed("Series Status"));
	status.options = ["Ongoing", "Complete", "Hiatus", "Canceled"]
		.iter()
		.map(|value| Cow::Borrowed(*value))
		.collect();

	let mut series_type = MultiSelectFilter::default();
	series_type.id = Cow::Borrowed("type");
	series_type.title = Some(Cow::Borrowed("Series Type"));
	series_type.options = ["Manga", "Manhwa", "Manhua", "OEL"]
		.iter()
		.map(|value| Cow::Borrowed(*value))
		.collect();

	let mut author = TextFilter::default();
	author.id = Cow::Borrowed("author");
	author.title = Some(Cow::Borrowed("Author"));
	author.placeholder = Some(Cow::Borrowed("Search by author"));

	let mut filters = vec![
		sort.into(),
		author.into(),
		genres.into(),
		status.into(),
		series_type.into(),
	];
	for (id, title) in [
		("official", "Official Translation"),
		("anime", "Anime Adaptation"),
		("adult", "Adult Content"),
	] {
		let mut filter = CheckFilter::default();
		filter.id = Cow::Borrowed(id);
		filter.title = Some(Cow::Borrowed(title));
		filter.can_exclude = true;
		filters.push(filter.into());
	}
	filters
}

fn genre_listing_slug(genre: &str) -> String {
	genre
		.chars()
		.map(|character| {
			if character.is_ascii_alphanumeric() {
				character.to_ascii_lowercase()
			} else {
				'-'
			}
		})
		.collect::<String>()
}

fn genre_from_listing_id(id: &str) -> Option<&'static str> {
	SEARCH_GENRES
		.iter()
		.copied()
		.find(|genre| id == format!("genre-{}", genre_listing_slug(genre)))
}

fn popular_genre_filter(genre: &str) -> Vec<FilterValue> {
	vec![
		FilterValue::Sort {
			id: "sort".into(),
			index: filter::listing_sort("popular").unwrap_or(2),
			ascending: false,
		},
		FilterValue::MultiSelect {
			id: "genre".into(),
			included: vec![genre.into()],
			excluded: Vec::new(),
		},
	]
}

fn search_url(query: Option<String>, page: i32, filters: Vec<FilterValue>) -> Result<String> {
	if page < 1 {
		bail!("Invalid page");
	}
	let offset = (page - 1) * FETCH_LIMIT;
	Ok(format!(
		"{BASE_URL}/search/data\
			?limit={FETCH_LIMIT}\
			&offset={offset}\
			&display_mode=Full+Display\
			&{}",
		filter::get_filters(query, filters)
	))
}

fn reject_cloudflare(html: &aidoku::imports::html::Document) -> Result<()> {
	let title = html
		.select_first("title")
		.and_then(|el| el.text())
		.unwrap_or_default();
	if title.contains("Cloudflare")
		|| title.contains("Just a moment")
		|| title.contains("Attention Required")
	{
		bail!("Website access blocked; open the source website and try again");
	}
	Ok(())
}

fn parse_search(html: &aidoku::imports::html::Document) -> Result<MangaPageResult> {
	reject_cloudflare(html)?;
	let entries = html
		.select("article:has(section)")
		.map(|elements| {
			elements
				.filter_map(|element| {
					let cover = element.select_first("img")?.attr("abs:src");

					let title_element = element.select_first("a")?;
					let mut title = title_element.text().unwrap_or_default();

					const OFFICIAL_PREFIX: &str = "Official ";
					if title.starts_with(OFFICIAL_PREFIX) {
						title = title[OFFICIAL_PREFIX.len()..].trim().into();
					}

					let url = title_element.attr("abs:href")?;
					let key = url.strip_prefix(BASE_URL).map(String::from)?;

					Some(Manga {
						key,
						title,
						cover,
						..Default::default()
					})
				})
				.collect::<Vec<Manga>>()
		})
		.unwrap_or_default();

	let has_next_page = html
		.select_first("button[hx-get*='/search/data'][hx-get*='offset=']")
		.is_some();

	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn append_detail_metadata(details: &Element, description: Option<String>) -> Option<String> {
	let mut sections = Vec::new();
	let mut associated_names = Vec::new();
	let mut related_series = Vec::new();
	if let Some(rows) = details.select("li") {
		for row in rows {
			if row.select_first("strong").is_some() {
				continue;
			}
			let mut parent = row.parent();
			let mut category = None;
			for _ in 0..4 {
				let Some(element) = parent else { break };
				if let Some(heading) = element.select_first("strong") {
					let heading = heading.text().unwrap_or_default();
					category = if heading.starts_with("Associated Name") {
						Some(0)
					} else if heading.starts_with("Related Series") {
						Some(1)
					} else {
						None
					};
					break;
				}
				parent = element.parent();
			}
			let Some(category) = category else { continue };
			let title = row
				.select_first("a")
				.and_then(|link| link.text())
				.or_else(|| row.text())
				.unwrap_or_default()
				.trim()
				.to_owned();
			if title.is_empty() {
				continue;
			}
			let relation = row
				.select_first("span")
				.and_then(|span| span.text())
				.unwrap_or_default()
				.trim()
				.to_owned();
			let entry = if relation.is_empty() {
				title
			} else {
				format!("{title} {relation}")
			};
			if category == 0 {
				associated_names.push(entry);
			} else {
				related_series.push(entry);
			}
		}
	}
	for (label, entries) in [
		("Associated Name(s)", associated_names),
		("Related Series(s)", related_series),
	] {
		if !entries.is_empty() {
			sections.push(format!("{label}:\n- {}", entries.join("\n- ")));
		}
	}
	if sections.is_empty() {
		return description;
	}
	let metadata = sections.join("\n\n");
	Some(match description.filter(|text| !text.trim().is_empty()) {
		Some(description) => format!("{}\n\n{metadata}", description.trim()),
		None => metadata,
	})
}

fn hot_series_key_from_cover(url: &str) -> Option<String> {
	let path = url.strip_prefix("https://temp.compsci88.com/cover/")?;
	let (variant, filename) = path.split_once('/')?;
	if !matches!(variant, "normal" | "small" | "fallback") {
		return None;
	}
	let (id, extension) = filename.rsplit_once('.')?;
	if !matches!(extension, "jpg" | "webp")
		|| id.len() != 26
		|| !id.bytes().all(|byte| {
			byte.is_ascii_digit() || (b'A'..=b'Z').contains(&byte) && !b"ILOU".contains(&byte)
		}) {
		return None;
	}
	Some(format!("/series/{id}"))
}

fn parse_hot_updates(html: &aidoku::imports::html::Document) -> Result<MangaPageResult> {
	reject_cloudflare(html)?;
	let mut entries: Vec<Manga> = Vec::new();
	if let Some(cards) = html.select("article[data-tip]") {
		for card in cards {
			let Some(image) = card.select_first("img") else {
				continue;
			};
			let Some(cover) = image.attr("abs:src") else {
				continue;
			};
			let Some(key) = hot_series_key_from_cover(&cover) else {
				continue;
			};
			if entries.iter().any(|entry| entry.key == key) {
				continue;
			}
			let title = card
				.select_first(".text-lg")
				.and_then(|element| element.text())
				.filter(|value| !value.trim().is_empty())
				.or_else(|| card.attr("data-tip"))
				.unwrap_or_default();
			if title.trim().is_empty() {
				continue;
			}
			entries.push(Manga {
				key,
				title,
				cover: Some(cover),
				..Default::default()
			});
		}
	}
	if entries.is_empty() {
		bail!("Hot Updates unavailable or site layout changed");
	}
	Ok(MangaPageResult {
		entries,
		has_next_page: false,
	})
}

impl Source for WeebCentral {
	fn new() -> Self {
		// 1 request per second
		// note: it may need to be adjusted (https://github.com/keiyoushi/extensions-source/pull/13628)
		set_rate_limit(1, 1, TimeUnit::Seconds);
		Self::default()
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let html = Request::get(search_url(query, page, filters)?)?.html()?;

		parse_search(&html)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let manga_url = format!("{BASE_URL}{}", manga.key);

		if needs_details {
			let html = Request::get(&manga_url)?.html()?;
			reject_cloudflare(&html)?;

			let (info_element, title_element) = html
				.select("section[x-data] > section")
				.as_ref()
				.and_then(|els| {
					let info = els.first();
					let title = els.last();
					match (info, title) {
						(Some(info), Some(title)) => Some((info, title)),
						_ => None,
					}
				})
				.ok_or_else(|| error!("Missing elements"))?;

			let get_text = |el: &Element, sel: &str| el.select_first(sel).and_then(|e| e.text());

			manga.title = get_text(&title_element, "h1").unwrap_or(manga.title);
			manga.cover = info_element
				.select_first("img")
				.and_then(|el| el.attr("abs:src"));
			manga.authors = info_element
				.select("ul > li:has(strong:contains(Author)) > span > a")
				.map(|els| els.filter_map(|el| el.text()).collect::<Vec<String>>());
			manga.description = append_detail_metadata(
				&title_element,
				get_text(&title_element, "li:has(strong:contains(Description)) > p"),
			);
			manga.url = Some(manga_url.clone());
			manga.tags = info_element
				.select("ul > li:has(strong:contains(Tag),strong:contains(Type)) a")
				.map(|els| els.filter_map(|el| el.text()).collect::<Vec<String>>());

			let status_str = info_element
				.select_first("ul > li:has(strong:contains(Status)) a")
				.and_then(|x| x.text())
				.unwrap_or_default();

			manga.status = match status_str.as_str() {
				"Complete" => MangaStatus::Completed,
				"Ongoing" => MangaStatus::Ongoing,
				"Hiatus" => MangaStatus::Hiatus,
				"Canceled" => MangaStatus::Cancelled,
				_ => MangaStatus::Unknown,
			};

			let tags = manga.tags.as_deref().unwrap_or(&[]);
			manga.content_rating = if tags
				.iter()
				.any(|e| matches!(e.as_str(), "Adult" | "Hentai" | "Mature"))
			{
				ContentRating::NSFW
			} else if tags.iter().any(|e| e == "Ecchi") {
				ContentRating::Suggestive
			} else {
				ContentRating::Safe
			};

			let type_str =
				get_text(&info_element, "ul > li:has(strong:contains(Type)) a").unwrap_or_default();
			manga.viewer = match type_str.as_str() {
				"Manhua" | "Manhwa" => Viewer::Webtoon,
				_ => Viewer::RightToLeft,
			};

			if needs_chapters {
				send_partial_result(&manga);
			}
		}

		if needs_chapters {
			let url = manga_url
				.rfind('/')
				.map(|pos| format!("{}/full-chapter-list", &manga_url[..pos]))
				.unwrap_or_else(|| manga_url);

			let html = Request::get(&url)?.html()?;
			reject_cloudflare(&html)?;

			manga.chapters = html.select("div[x-data]").map(|elements| {
				elements
					.filter_map(|element| {
						let url = element
							.select_first("a")
							.and_then(|el| el.attr("abs:href"))?;

						let key = url.strip_prefix(BASE_URL)?.into();

						let title = element
							.select_first("span.flex > span")
							.and_then(|el| el.text());

						let (final_title, chapter_number, volume_number) = chapter_metadata(title);

						let date_uploaded = element
							.select_first("time[datetime]")
							.and_then(|el| el.attr("datetime"))
							.and_then(|dt| chrono::DateTime::parse_from_rfc3339(&dt).ok())
							.map(|d| d.timestamp());

						Some(Chapter {
							key,
							title: final_title,
							chapter_number,
							volume_number,
							date_uploaded,
							url: Some(url),
							..Default::default()
						})
					})
					.map(|chapter| with_series_thumbnail(chapter, &manga.cover))
					.collect::<Vec<_>>()
			});
		}
		manga.update_strategy = library_update_strategy(manga.status);

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		self.load_reader(&chapter.key, current_date(), |url| Ok(Request::get(url)?.html()?))
	}
}

impl WeebCentral {
	fn load_reader(
		&self,
		key: &str,
		now: i64,
		fetch: impl FnOnce(&str) -> Result<Document>,
	) -> Result<Vec<Page>> {
		let url = format!(
			"{BASE_URL}{}/images?is_prev=False&reading_style=long_strip",
			key
		);
		if let Some(pages) = self.pages.pages(&url, now) {
			return Ok(pages);
		}
		let html = fetch(&url)?;
		reject_cloudflare(&html)?;

		let pages = parse_reader_pages(&html);
		if pages.is_empty() {
			bail!("Reader returned no valid pages");
		}

		self.pages.remember_pages(url, now, &pages);
		Ok(pages)
	}
}

impl ListingProvider for WeebCentral {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if page < 1 {
			bail!("Invalid page");
		}
		if let Some(index) = filter::listing_sort(&listing.id) {
			return self.get_search_manga_list(
				None,
				page,
				vec![FilterValue::Sort {
					id: "sort".into(),
					index,
					ascending: false,
				}],
			);
		}
		if let Some(genre) = genre_from_listing_id(&listing.id) {
			return self.get_search_manga_list(None, page, popular_genre_filter(genre));
		}
		if listing.id == "hot" {
			if page > 1 {
				return Ok(MangaPageResult {
					entries: Vec::new(),
					has_next_page: false,
				});
			}
			let html = Request::get(format!("{BASE_URL}/hot-updates"))?.html()?;
			return parse_hot_updates(&html);
		} else {
			bail!("Invalid listing");
		}
	}
}

impl DynamicListings for WeebCentral {
	fn get_dynamic_listings(&self) -> Result<Vec<Listing>> {
		Ok(SEARCH_GENRES
			.iter()
			.map(|genre| Listing {
				id: format!("genre-{}", genre_listing_slug(genre)),
				name: (*genre).into(),
				..Default::default()
			})
			.collect())
	}
}

impl DynamicFilters for WeebCentral {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(search_filters())
	}
}

impl Home for WeebCentral {
	fn get_home(&self) -> Result<HomeLayout> {
		let html = Request::get(BASE_URL)?.html()?;
		reject_cloudflare(&html)?;

		fn parse_manga_with_chapter(el: &Element) -> Option<MangaWithChapter> {
			let mut links = el.select("a")?;
			let manga_key = links
				.first()?
				.attr("href")?
				.trim_start_matches(BASE_URL)
				.into();
			let chapter_link = links.next_back()?;
			let chapter_key = chapter_link
				.attr("href")?
				.trim_start_matches(BASE_URL)
				.into();
			let cover = el.select_first("img")?.attr("src");
			let title = el.select_first(".text-lg")?.text()?;
			let chapter_number = chapter_link
				.select_first("div.flex > span")?
				.text()
				.as_ref()
				.and_then(|t| t.rsplit(' ').next())
				.and_then(|num| num.parse::<f32>().ok());
			let date_uploaded = el
				.select_first("time[datetime]")
				.and_then(|el| el.attr("datetime"))
				.and_then(|dt| chrono::DateTime::parse_from_rfc3339(&dt).ok())
				.map(|d| d.timestamp());
			Some(MangaWithChapter {
				manga: Manga {
					key: manga_key,
					title,
					cover,
					..Default::default()
				},
				chapter: Chapter {
					key: chapter_key,
					chapter_number,
					date_uploaded,
					..Default::default()
				},
			})
		}

		fn parse_manga(el: &Element) -> Option<Manga> {
			let key = el
				.select_first("a")?
				.attr("href")?
				.trim_start_matches(BASE_URL)
				.into();
			let cover = el.select_first("img")?.attr("src");
			let title = el.select_first(".text-lg")?.text()?;
			Some(Manga {
				key,
				title,
				cover,
				..Default::default()
			})
		}

		let hot_updates = html
			.select("section:has(h2:contains(Hot Updates)) article:not(.hidden)")
			.map(|els| {
				els.filter_map(|el| parse_manga_with_chapter(&el))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();

		let latest_updates = html
			.select("section:has(h2:contains(Latest Updates)) article")
			.map(|els| {
				els.filter_map(|el| parse_manga_with_chapter(&el))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();

		let recommendations = html
			.select(
				"section:has(span:contains(Recommendations)) li.glide__slide:not(.glide__slide--clone)",
			)
			.map(|els| {
				els.filter_map(|el| parse_manga(&el).map(Into::into))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();

		Ok(HomeLayout {
			components: vec![
				HomeComponent {
					title: Some("Hot Updates".into()),
					subtitle: None,
					value: aidoku::HomeComponentValue::MangaChapterList {
						page_size: Some(3),
						entries: hot_updates,
						listing: Some(Listing {
							id: "hot".into(),
							name: "Hot Updates".into(),
							..Default::default()
						}),
					},
				},
				HomeComponent {
					title: Some("Latest Updates".into()),
					subtitle: None,
					value: aidoku::HomeComponentValue::MangaChapterList {
						page_size: Some(3),
						entries: latest_updates,
						listing: Some(Listing {
							id: "latest".into(),
							name: "Latest Updates".into(),
							..Default::default()
						}),
					},
				},
				HomeComponent {
					title: Some("Recommendations".into()),
					subtitle: None,
					value: aidoku::HomeComponentValue::Scroller {
						entries: recommendations,
						listing: None,
					},
				},
			],
		})
	}
}

impl ImageRequestProvider for WeebCentral {
	fn get_image_request(
		&self,
		url: String,
		_context: Option<aidoku::PageContext>,
	) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", REFERER))
	}
}

impl PageDescriptionProvider for WeebCentral {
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

impl DeepLinkHandler for WeebCentral {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let Some(rest) = url.strip_prefix("https://") else {
			return Ok(None);
		};
		let Some((host, path)) = rest.split_once('/') else {
			return Ok(None);
		};
		if host != BASE_URL.trim_start_matches("https://")
			|| !(path.starts_with("series/") || path.starts_with("chapters/"))
		{
			return Ok(None);
		}

		let key = format!("/{path}");

		const SERIES_PATH: &str = "/series";
		const CHAPTER_PATH: &str = "/chapters";

		if key.starts_with(SERIES_PATH) {
			// ex: https://weebcentral.com/series/01J76XYEZYBE7Y3MEY7AEQ8MQN/Solo-Max-Level-Newbie
			Ok(Some(DeepLinkResult::Manga { key }))
		} else if key.starts_with(CHAPTER_PATH) {
			// ex: https://weebcentral.com/chapters/01JXNANGY619TDR9F4FST2M5E8
			let html = Request::get(&url)?.html()?;
			let manga_key = html
				.select_first("main a")
				.and_then(|e| e.attr("href"))
				.and_then(|url| url.strip_prefix(BASE_URL).map(|s| s.to_owned()))
				.ok_or(AidokuError::message("Missing manga key"))?;

			Ok(Some(DeepLinkResult::Chapter {
				manga_key,
				key: key.into(),
			}))
		} else {
			Ok(None)
		}
	}
}

register_source!(
	WeebCentral,
	ListingProvider,
	DynamicListings,
	DynamicFilters,
	Home,
	ImageRequestProvider,
	PageDescriptionProvider,
	DeepLinkHandler
);
