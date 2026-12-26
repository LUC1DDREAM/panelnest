"""Generate public PanelNest pages and preserve installed legacy aliases."""
import hashlib
from html import escape as esc
import json
import os
from pathlib import Path
import re
import shutil
from urllib.parse import quote, urlparse

HERE = Path(__file__).resolve().parent
LOCALES = json.loads((HERE/'site-locales.json').read_text(encoding='utf-8'))
DEFAULT_URL = 'https://luc1ddream.github.io/panelnest/'
FEATURE_LABELS = ('search', 'details', 'chapters', 'pages', 'home', 'listings',
                  'dynamic-listings', 'dynamic-filters', 'deep-links', 'image-request',
                  'alternate-covers', 'page-descriptions', 'web-login', 'migration', 'notifications')


LOGOS = {
    'en.luc1d-asurascans': 'asurascans.png',
    'en.luc1d-weebcentral': 'weebcentral.svg',
    'multi.luc1d-webtoon': 'webtoon.png',
    'multi.luc1d-hentaifox': 'hentaifox.svg',
    'multi.luc1d-imhentai': 'imhentai.svg',
    'multi.luc1d-nhentai': 'nhentai.svg',
}

SYMBOLS = """<svg class="defs" xmlns="http://www.w3.org/2000/svg"><defs>
<symbol id="globe" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4" ry="9.5"/><path d="M3 9h18M3 15h18"/></symbol>
<symbol id="moon" viewBox="0 0 24 24"><path d="M21 14A9.5 9.5 0 0 1 10 3a9.5 9.5 0 1 0 11 11Z"/></symbol>
<symbol id="sun" viewBox="0 0 24 24"><circle cx="12" cy="12" r="4.5"/><path d="M12 1v3m0 16v3M1 12h3m16 0h3M4 4l2 2m12 12 2 2M4 20l2-2M18 6l2-2"/></symbol>
<symbol id="copy" viewBox="0 0 24 24"><rect x="8" y="8" width="12" height="13" rx="3"/><path d="M15 5V4Q15 2 12 2H6Q3 2 3 5V13Q3 16 6 16"/></symbol>
<symbol id="arrow" viewBox="0 0 24 24"><path d="M9 5l7 7-7 7"/></symbol>
<symbol id="plus" viewBox="0 0 24 24"><path d="M12 4v16M4 12h16"/></symbol>
<symbol id="tick" viewBox="0 0 24 24"><path d="M3 12l6 6L21 6"/></symbol>
</defs></svg>"""


def glyph(name):
    return f'<svg aria-hidden="true"><use href="#{name}"/></svg>'


def header(prefix, locale_path, languages, t):
    return f'''{SYMBOLS}
<header><div class="wrap bar">
<a class="brand" href="{locale_path}"><img src="{prefix}assets/mark.svg" width="34" height="34" alt="">PanelNest</a>
<nav aria-label="{t['sources']}"><a href="{locale_path}#sources">{t['sources']}</a><a href="{locale_path}#setup">{t['guide']}</a><a href="{locale_path}#help">{t['help']}</a></nav>
<div class="utils"><details class="languages"><summary>{glyph('globe')}{t['native']}<svg class="down" aria-hidden="true"><use href="#arrow"/></svg></summary><nav aria-label="{t['language']}">{languages}</nav></details>
<button id="theme-toggle" data-light="{t['light_mode']}" data-dark="{t['dark_mode']}" hidden>{glyph('moon')}<span class="sr"></span></button></div>
</div></header>'''


def footer(prefix, locale_path, repository, t):
    return f'''<footer><a class="brand" href="{locale_path}"><img src="{prefix}assets/mark.svg" width="28" alt="">PanelNest</a>
<div><p>{t['footer']}</p><p>{t['privacy']}</p><a href="{locale_path}guides/add-aidoku-source-list/">{t['source_guide']}</a> · <a href="{prefix}experimental/build-report.json">{t['evidence']}</a></div>
<a href="https://github.com/{repository}">GitHub ↗</a></footer>'''


def render(root, base, repository):
    catalog = json.loads((root/'experimental/index.json').read_text(encoding='utf-8'))
    order = {key: i for i, key in enumerate(LOGOS)}
    sources = sorted(catalog['sources'], key=lambda row: order.get(row['id'], len(order)))
    list_url = base+'index.min.json'
    import_url = 'https://aidoku.app/add-source-list/?url='+quote(list_url, safe='')
    prefix = urlparse(base).path
    assets = prefix+'assets/'
    shutil.copytree(HERE/'site-assets', root/'assets', dirs_exist_ok=True)
    routes = [('', 'en'), ('experimental/', 'en')]+[(lang+'/', lang) for lang in LOCALES]
    for route, lang in routes:
        t = {k: esc(v) for k, v in LOCALES[lang].items()}
        canonical = base if lang == 'en' else base+lang+'/'
        alternates = ''.join(f'<link rel="alternate" hreflang="{code}" href="{base if code == "en" else base+code+"/"}">' for code in LOCALES)
        alternates += f'<link rel="alternate" hreflang="x-default" href="{base}">'
        locale_route = '' if lang == 'en' else lang+'/'
        locale_path = prefix+locale_route
        languages = ''.join(f'<a href="{prefix if code == "en" else prefix+code+"/"}" lang="{code}" hreflang="{code}" data-language="{code}"'+(' aria-current="page"' if code==lang else '')+f'>{esc(data["native"])}</a>' for code,data in LOCALES.items())
        guide_path = locale_path+'guides/add-aidoku-source-list/'
        cards = []
        for item in sources:
            name = esc(item.get('name', item['id']))
            icon = item.get('iconURL')
            # Catalog assets must stay local, including in fixtures and future builds.
            if icon and (urlparse(icon).scheme or icon.startswith('/') or '..' in Path(icon).parts):
                raise ValueError('Source icon must be a local catalog asset')
            logo = LOGOS.get(item['id'])
            src = assets+'logos/'+logo if logo else prefix+'experimental/'+esc(icon or '')
            image = f'<img src="{src}" alt="" width="62" height="62">' if logo or icon else ''
            name = name.removesuffix(' [PN]')
            codes = item.get('languages', [])
            multiple = 'multi' in codes or len(codes) > 1
            language = t['multi'] if multiple else t['english'] if codes == ['en'] else esc(', '.join(codes))
            filters = ' '.join(k for k, show in [('en','en' in codes), ('multi',multiple)] if show)
            adult = f'<b title="{t["adult"]}">18+</b>' if item.get('contentRating')==2 else ''
            implemented = set(item.get('features', ()))
            feature_labels = [t['feature_' + key] for key in FEATURE_LABELS if key in implemented]
            feature_text = ' · '.join(feature_labels)
            listings = item.get('listings', [])
            listing_text = ', '.join(esc(str(value)) for value in listings)
            capabilities = (f'<p class="capabilities">{esc(feature_text)}</p>' if feature_text else '')
            discovery = (f'<p class="discovery"><strong>{t["discovery"]}:</strong> {listing_text}</p>'
                         if listing_text else '')
            limitations = item.get('limitations')
            if limitations and limitations is True:
                limitations = t['limitation']
            limitation_text = (f'<p class="limitations">{esc(str(limitations))}</p>'
                               if limitations else '')
            source_path = locale_path+'sources/'+quote(str(item['id']), safe='-._')+'/'
            cards.append(f'''<article class="source-card" id="source-{esc(item['id'])}" data-langs="{filters}">
<a class="card" href="{source_path}">{image}<div><h3>{name}{adult}</h3>
<p class="meta">{language}<i>·</i>v{esc(str(item.get("version","")))}</p></div>{glyph('arrow')}</a>
<template>{image}<h2 id="modalHeading">{name}{adult}</h2><p>{t['version']} {esc(str(item.get("version","")))} · {language}</p>
<h3>{t['source_features']}</h3>{capabilities}{discovery}{limitation_text}<a href="{source_path}">{t['card_details']} ↗</a></template>
</article>''')
        steps = ''.join(f'<li><h3>{t[f"step{i}"]}</h3><p>{t[f"body{i}"]}</p>'+('<a href="https://aidoku.app/">aidoku.app ↗</a>' if i==1 else '')+'</li>' for i in range(1,4))
        faq = ''.join(f'<details><summary>{t[f"q{i}"]}{glyph("plus")}</summary><p>{t[f"a{i}"]}</p></details>' for i in range(1,5))
        schema = json.dumps({'@context':'https://schema.org','@graph':[
            {'@type':'WebSite','@id':base+'#website','name':'PanelNest','url':base,'inLanguage':list(LOCALES)},
            {'@type':'CollectionPage','@id':canonical+'#webpage','url':canonical,
             'name':LOCALES[lang]['title'],'description':LOCALES[lang]['description'],
             'inLanguage':lang,'isPartOf':{'@id':base+'#website'},
             'mainEntity':{'@type':'ItemList','numberOfItems':len(sources),'itemListElement':[
                 {'@type':'ListItem','position':i,'name':s.get('name',s['id']),
                  'url':canonical+'#source-'+quote(str(s['id']), safe='-._')}
                 for i,s in enumerate(sources,1)]}}
        ]}, ensure_ascii=False).replace('<','\\u003c')
        html = f'''<!doctype html>
<html lang="{lang}" data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="google-site-verification" content="WWwPJxNyRoW9NBZ3JSonNBXYxp76m_qN3I87ieOerE8" />
<title>{t['title']}</title><meta name="description" content="{t['description']}"><meta name="theme-color" content="#101723">
<link rel="canonical" href="{canonical}">{alternates}
<meta property="og:type" content="website"><meta property="og:site_name" content="PanelNest"><meta property="og:title" content="{t['title']}"><meta property="og:description" content="{t['description']}"><meta property="og:url" content="{canonical}"><meta property="og:image" content="{base}assets/social.png"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta property="og:image:alt" content="PanelNest">
<meta name="twitter:card" content="summary_large_image"><meta name="twitter:title" content="{t['title']}"><meta name="twitter:description" content="{t['description']}"><meta name="twitter:image" content="{base}assets/social.png">
<link rel="icon" href="{assets}mark.svg" type="image/svg+xml"><script src="{assets}theme.js"></script><link rel="stylesheet" href="{assets}site.css"><script src="{assets}site.js" defer></script><script type="application/ld+json">{schema}</script></head>
<body data-base="{prefix}" data-auto-language="{str(route in ('','experimental/')).lower()}"><a class="skip" href="#main">{t['skip']}</a>
{header(prefix,locale_path,languages,t)}
<main id="main">
<section class="hero"><div class="scene"><img src="{assets}landscape.svg" alt="" fetchpriority="high"></div>
<div class="center"><img src="{assets}mark.svg" width="90" height="90" class="hero-icon" alt="">
<h1>{t['hero']}</h1><p class="intro">{t['sub']}</p>
<div class="actions"><a class="button primary" id="import-list" href="{import_url}">{glyph('plus')}{t['add']}</a>
<button id="copy-url" hidden>{glyph('copy')}<span>{t['link']}</span></button></div></div></section>
<div class="wrap">
<section id="sources"><div class="row"><h2>{t['sources']}<small id="count" aria-live="polite">{len(sources)}</small></h2>
<div class="switch" role="group" aria-label="{t['language']}" hidden><button data-filter="all" aria-pressed="true">{t['all']}</button><button data-filter="en" aria-pressed="false">{t['english']}</button><button data-filter="multi" aria-pressed="false">{t['multi']}</button></div></div>
<div class="grid" id="cards">{''.join(cards) or '<p>'+t['empty']+'</p>'}</div></section>
<section id="setup"><h2>{t['guide']}</h2><ol class="grid steps">{steps}</ol>
<div class="manual"><span>{t['manual']}</span><code tabindex="0" id="list-url">{list_url}</code>
<button id="copy2" hidden>{t['copy']}</button></div>
<p id="copy-status" role="status" data-success="{t['copied']}" data-failure="{t['copyfail']}"></p>
<p class="note">{t['prereq']} <a href="{guide_path}">{t['source_guide']} →</a></p></section>
<section id="help"><h2 id="faq-title">{t['faq_title']}</h2><div id="faq">{faq}</div><p class="list-note">{t['notice']}</p>
<div class="links"><a href="https://github.com/{repository}/issues/new?template=bug-report.yml">{t['report']}</a><a href="https://github.com/{repository}/issues/new?template=source-request.yml">{t['request']}</a></div><p class="note">{t['helptext']}</p></section>
{footer(prefix,locale_path,repository,t)}</div></main>
<dialog aria-labelledby="modalHeading"><button id="dismiss" aria-label="{t['close']}">{glyph('plus')}</button><div id="detail"></div></dialog>
</body></html>'''
        destination = root/route/'index.html'
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(html, encoding='utf-8')
    def render_detail(route, lang, canonical, title, description, crumbs, content, schema):
        t = {k: esc(v) for k, v in LOCALES[lang].items()}
        locale_route = '' if lang == 'en' else lang+'/'
        locale_path = prefix+locale_route
        relative_route = route[len(locale_route):]
        relative_url_route = relative_route.rstrip('/')+'/'
        alternates = ''.join(
            f'<link rel="alternate" hreflang="{code}" href="{base if code == "en" else base+code+"/"}{relative_url_route}">'
            for code in LOCALES
        )+f'<link rel="alternate" hreflang="x-default" href="{base+relative_url_route}">'
        languages = ''.join(
            f'<a href="{prefix if code == "en" else prefix+code+"/"}{relative_url_route}" lang="{code}" hreflang="{code}" data-language="{code}"'
            +(' aria-current="page"' if code==lang else '')+f'>{esc(data["native"])}</a>'
            for code,data in LOCALES.items()
        )
        schema_text = json.dumps(schema, ensure_ascii=False).replace('<','\\u003c')
        breadcrumb_html = ' <span aria-hidden="true">/</span> '.join(
            f'<a href="{href}">{esc(label)}</a>' if href else f'<span aria-current="page">{esc(label)}</span>'
            for label,href in crumbs
        )
        html = f'''<!doctype html>
<html lang="{lang}" data-theme="dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="google-site-verification" content="WWwPJxNyRoW9NBZ3JSonNBXYxp76m_qN3I87ieOerE8"><meta name="theme-color" content="#101723">
<title>{esc(title)}</title><meta name="description" content="{esc(description)}"><link rel="canonical" href="{canonical}">{alternates}
<meta property="og:type" content="website"><meta property="og:site_name" content="PanelNest"><meta property="og:title" content="{esc(title)}"><meta property="og:description" content="{esc(description)}"><meta property="og:url" content="{canonical}"><meta property="og:image" content="{base}assets/social.png"><meta property="og:image:width" content="1200"><meta property="og:image:height" content="630"><meta property="og:image:alt" content="PanelNest">
<meta name="twitter:card" content="summary_large_image"><meta name="twitter:title" content="{esc(title)}"><meta name="twitter:description" content="{esc(description)}"><meta name="twitter:image" content="{base}assets/social.png">
<link rel="icon" href="{prefix}assets/mark.svg" type="image/svg+xml"><script src="{prefix}assets/theme.js"></script><link rel="stylesheet" href="{prefix}assets/site.css"><script src="{prefix}assets/site.js" defer></script><script type="application/ld+json">{schema_text}</script></head>
<body data-base="{prefix}" data-auto-language="false"><a class="skip" href="#main">{t['skip']}</a>
{header(prefix,locale_path,languages,t)}
<main id="main" class="wrap"><nav class="breadcrumbs" aria-label="Breadcrumb">{breadcrumb_html}</nav><article class="seo-page">{content}</article></main>
<div class="wrap">{footer(prefix,locale_path,repository,t)}</div></body></html>'''
        destination = root/route/'index.html'
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(html, encoding='utf-8')

    for lang in LOCALES:
        locale_path = '' if lang == 'en' else lang+'/'
        locale_url = base+locale_path
        guide_route = locale_path+'guides/add-aidoku-source-list'
        guide_url = locale_url+'guides/add-aidoku-source-list/'
        t = {k: esc(v) for k, v in LOCALES[lang].items()}
        manual_url = base+'index.min.json'
        import_url = 'https://aidoku.app/add-source-list/?url='+quote(manual_url, safe='')
        guide_title = LOCALES[lang]['guide_title']
        guide_description = LOCALES[lang]['guide_description']
        guide_content = f'''<p class="eyebrow">PanelNest / Aidoku</p><h1>{t['guide_headline']}</h1><p class="intro">{t['guide_intro']}</p><p class="guide-note">{t['guide_requirement']}</p>
<ol class="steps"><li><h2>{t['step1']}</h2><p>{t['body1']}</p><a href="https://aidoku.app/">aidoku.app ↗</a></li><li><h2>{t['step2']}</h2><p>{t['body2']}</p><a class="button primary" href="{import_url}">{t['add']} ↗</a></li><li><h2>{t['step3']}</h2><p>{t['body3']}</p></li></ol>
<section class="guide-section"><h2>{t['guide_updates_title']}</h2><p>{t['guide_updates']}</p></section><section class="guide-section"><h2>{t['guide_troubleshooting']}</h2><details><summary>{t['guide_filter_title']}</summary><p>{t['guide_filter']}</p></details><details><summary>{t['guide_add_title']}</summary><p>{t['guide_add_help']}</p></details><details><summary>{t['guide_site_title']}</summary><p>{t['guide_site']}</p></details><details><summary>{t['guide_legacy_title']}</summary><p>{t['guide_legacy']}</p></details></section>
<div class="manual"><div><h2>{t['manual']}</h2><code>{esc(manual_url)}</code></div><a class="button secondary" href="{prefix}{locale_path}#sources">{t['guide_catalog']}</a></div>'''
        guide_schema = {'@context':'https://schema.org','@graph':[
            {'@type':'WebSite','@id':base+'#website','name':'PanelNest','url':base,'inLanguage':list(LOCALES)},
            {'@type':'WebPage','@id':guide_url+'#webpage','url':guide_url,'name':guide_title,
             'description':guide_description,'inLanguage':lang,'isPartOf':{'@id':base+'#website'}},
            {'@type':'BreadcrumbList','itemListElement':[
                {'@type':'ListItem','position':1,'name':'PanelNest','item':locale_url},
                {'@type':'ListItem','position':2,'name':guide_title,'item':guide_url}]}
        ]}
        render_detail(guide_route,lang,guide_url,guide_title,guide_description,
                      [(t['sources'],prefix+locale_path+'#sources'),(guide_title,None)],guide_content,guide_schema)
        for item in sources:
            source_id = str(item['id'])
            source_slug = quote(source_id, safe='-._')
            source_route = locale_path+'sources/'+source_slug
            source_url = locale_url+'sources/'+source_slug+'/'
            source_name = str(item.get('name',source_id))
            display_name = re.sub(r'\s*\[PN\]$', '', source_name)
            source_name_html = esc(source_name)
            source_name_plain = esc(display_name)
            site_url = str(item.get('baseURL',''))
            parsed_site = urlparse(site_url)
            site_name = parsed_site.netloc or site_url
            feeds = [str(value) for value in item.get('listings',[])]
            feed_summary = ', '.join(feeds[:3]) if feeds else LOCALES[lang]['catalog']
            source_title = LOCALES[lang]['source_title'].format(name=display_name)
            source_heading = esc(LOCALES[lang]['source_heading'].format(name=display_name))
            source_eyebrow = t['source_eyebrow']
            source_description = LOCALES[lang]['source_description'].format(name=display_name,feeds=feed_summary)
            features = [t['feature_'+key] for key in FEATURE_LABELS if key in set(item.get('features',()))]
            feature_html = ''.join(f'<li>{label}</li>' for label in features)
            feed_html = ''.join(f'<li>{esc(feed)}</li>' for feed in feeds)
            language_labels = [t['english'] if code=='en' else t['multi'] if code=='multi' else esc(code)
                               for code in item.get('languages',[])]
            language_text = ' · '.join(language_labels)
            limitations = item.get('limitations')
            if limitations is True:
                limitations = t['limitation']
            notes = f'<section class="guide-section"><h2>{t["source_notes"]}</h2><p>{esc(str(limitations))}</p></section>' if limitations else ''
            website_link = ''
            if parsed_site.scheme == 'https' and parsed_site.netloc:
                website_link = f'<a class="button secondary" href="{esc(site_url)}">{t["source_website"].format(name=source_name_html)} ↗</a>'
            repo_url = f'https://github.com/{repository}/tree/main/rust/{source_slug}'
            logo = LOGOS.get(source_id)
            source_icon = f'<img class="detail-logo" src="{assets}logos/{logo}" alt="" width="76" height="76">' if logo else ''
            source_content = f'''{source_icon}<p class="eyebrow">{source_eyebrow}</p><h1>{source_heading}</h1><p class="intro">{esc(LOCALES[lang]['source_intro'].format(name=display_name,site=site_name))}</p>
<div class="actions"><a class="button primary" href="{import_url}">{t['source_add']} ↗</a><a class="button secondary" href="{prefix}{locale_path}guides/add-aidoku-source-list/">{t['source_guide']}</a>{website_link}</div>
<div class="detail-facts"><p><strong>{t['source_version']}:</strong> {esc(str(item.get('version','')))}</p><p><strong>{t['source_languages']}:</strong> {language_text}</p></div>
<section class="guide-section"><h2>{t['source_features']}</h2><ul class="detail-list">{feature_html}</ul></section>
<section class="guide-section"><h2>{t['source_feeds']}</h2><ul class="detail-list">{feed_html}</ul></section>{notes}
<p class="subpage-link"><a href="{esc(repo_url)}">{t['source_code']} ↗</a> · <a href="{prefix}{locale_path}#sources">{t['source_all']}</a></p>'''
            source_schema = {'@context':'https://schema.org','@graph':[
                {'@type':'WebSite','@id':base+'#website','name':'PanelNest','url':base,'inLanguage':list(LOCALES)},
                {'@type':'WebPage','@id':source_url+'#webpage','url':source_url,'name':source_title,
                 'description':source_description,'inLanguage':lang,'isPartOf':{'@id':base+'#website'},
                 'mainEntity':{'@type':'SoftwareSourceCode','name':source_name,'codeRepository':repo_url,
                               'programmingLanguage':'Rust','runtimePlatform':'Aidoku for iOS and iPadOS'}},
                {'@type':'BreadcrumbList','itemListElement':[
                    {'@type':'ListItem','position':1,'name':'PanelNest','item':locale_url},
                    {'@type':'ListItem','position':2,'name':t['sources'],'item':locale_url+'#sources'},
                    {'@type':'ListItem','position':3,'name':source_name,'item':source_url}]}
            ]}
            render_detail(source_route,lang,source_url,source_title,source_description,
                          [(t['sources'],prefix+locale_path+'#sources'),(source_name,None)],
                          source_content,source_schema)
    sitemap_groups = [(base,[base if code=='en' else base+code+'/' for code in LOCALES])]
    sitemap_groups += [(base+'guides/add-aidoku-source-list/',
                        [base+('' if code=='en' else code+'/')+'guides/add-aidoku-source-list/' for code in LOCALES])]
    for item in sources:
        slug=quote(str(item['id']),safe='-._')
        sitemap_groups.append((base+'sources/'+slug+'/',
            [base+('' if code=='en' else code+'/')+'sources/'+slug+'/' for code in LOCALES]))
    sitemap_entries=[]
    for url,localized in sitemap_groups:
        alternates=''.join(f'<xhtml:link rel="alternate" hreflang="{code}" href="{esc(href)}"/>' for code,href in zip(LOCALES,localized))
        alternates+=f'<xhtml:link rel="alternate" hreflang="x-default" href="{esc(localized[0])}"/>'
        sitemap_entries.extend(f'<url><loc>{esc(href)}</loc>{alternates}</url>' for href in localized)
    (root/'sitemap.xml').write_text('<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">'+''.join(sitemap_entries)+'</urlset>', encoding='utf-8')
    (root/'robots.txt').write_text('User-agent: *\nAllow: /\nSitemap: '+base+'sitemap.xml\n',encoding='utf-8')


def prepare(root, base=None, repository=None):
    base = (base or os.getenv('PANELNEST_SITE_URL', DEFAULT_URL)).rstrip('/')+'/'
    repository = repository or os.getenv('GITHUB_REPOSITORY', 'LUC1DDREAM/panelnest')
    if urlparse(base).scheme != 'https' or not urlparse(base).netloc:
        raise ValueError('Canonical site URL must be HTTPS')
    report = json.loads((root/'build-report.json').read_text())
    if report.get('release') is not True:
        raise ValueError('Only explicitly authorized release builds accepted')
    experimental = root/'experimental'
    if experimental.exists():
        raise ValueError('Already prepared')
    files = list(root.iterdir())
    experimental.mkdir()
    for path in files:
        shutil.move(str(path), str(experimental/path.name))
    catalog = json.loads((experimental/'index.json').read_text(encoding='utf-8'))
    catalog['name'] = 'PanelNest'
    # Identical lists resolve assets at either base; keep installed legacy paths.
    for folder in ('sources', 'icons'):
        if (experimental/folder).exists():
            shutil.copytree(experimental/folder, root/folder)
    for name in ('index.json','index.min.json'):
        data = json.dumps(catalog, ensure_ascii=False)+'\n'
        (root/name).write_text(data, encoding='utf-8')
        (experimental/name).write_text(data, encoding='utf-8')
    (root/'.nojekyll').touch()
    render(root, base, repository)
    checksums = [f'{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(root).as_posix()}' for p in sorted(root.rglob('*')) if p.is_file() and p != root/'CHECKSUMS.sha256']
    (root/'CHECKSUMS.sha256').write_text('\n'.join(checksums)+'\n')


if __name__ == '__main__':
    prepare(HERE.parent/'dist')
