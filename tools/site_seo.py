#!/usr/bin/env python3
"""Generate crawl files and validate metadata for the public HTML pages (stdlib only)."""
import argparse
from collections import Counter
from html.parser import HTMLParser
from datetime import date, datetime
from pathlib import Path
import json
import re
import sys
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / 'docs'
ORIGIN = 'https://morletdb.com'


class Metadata(HTMLParser):
    def __init__(self):
        super().__init__()
        self.canonicals = []
        self.descriptions = []
        self.social_urls = []
        self.titles = []
        self.in_title = False
        self.in_head = False

    def handle_starttag(self, tag, attrs):
        if tag == 'head':
            self.in_head = True
        if not self.in_head:
            return
        attrs = dict(attrs)
        if tag == 'title':
            self.in_title = True
            self.titles.append('')
        if tag == 'link' and 'canonical' in attrs.get('rel', '').split():
            self.canonicals.append(attrs.get('href', ''))
        if tag == 'meta' and attrs.get('name') == 'description':
            self.descriptions.append(attrs.get('content', ''))
        if tag == 'meta' and attrs.get('property') == 'og:url':
            self.social_urls.append(attrs.get('content', ''))

    def handle_endtag(self, tag):
        if tag == 'head':
            self.in_head = False
        if tag == 'title':
            self.in_title = False

    def handle_data(self, data):
        if self.in_title:
            self.titles[-1] += data


DATE = re.compile(r'\b(\d{1,2}) (January|February|March|April|May|June|July|August|September|October|November|'
                  r'December)(?: (\d{4}))?\b')


class Dates(HTMLParser):
    """The JSON-LD blocks and the byline of a post, whatever the attribute order or quoting."""
    def __init__(self):
        super().__init__()
        self.ld, self.byline, self._in = [], '', None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == 'script' and (attrs.get('type') or '').strip().lower() == 'application/ld+json':
            self._in = 'ld'
            self.ld.append('')
        elif tag == 'span' and 'byline' in (attrs.get('class') or '').split() and not self.byline:
            self._in = 'byline'

    def handle_endtag(self, tag):
        if (self._in == 'ld' and tag == 'script') or (self._in == 'byline' and tag == 'span'):
            self._in = None

    def handle_data(self, data):
        if self._in == 'ld':
            self.ld[-1] += data
        elif self._in == 'byline':
            self.byline += data


def _iso(day, month, year):
    try:
        return datetime.strptime(f'{day} {month} {year}', '%d %B %Y').date()
    except ValueError:
        return None


def published(path):
    """A blog post's date for the sitemap's lastmod, taken from its content so that a release that only updates the
    version in the footer does not mark every page modified: a valid dateModified in its JSON-LD; else the byline's
    "updated <date>" (a year-less one takes the publication year, or the next if that would precede publication); else
    the publication date: the first dated match in the byline outside "updated", or on the page when there is no
    byline. None when there is no valid publication date."""
    dates = Dates()
    dates.feed(path.read_text())
    for block in dates.ld:
        try:
            data = json.loads(block)
            modified = data.get('dateModified') if isinstance(data, dict) else None
            if modified:
                return date.fromisoformat(str(modified)[:10]).isoformat()
        except ValueError:
            continue
    upd = re.search(r'updated\s+' + DATE.pattern, dates.byline, re.I)
    before_update = dates.byline[:upd.start()] if upd else dates.byline
    dated = [m for m in DATE.finditer(before_update) if m.group(3)]
    if not dated and not dates.byline.strip():        # no byline: the first dated match on the page
        dated = [m for m in DATE.finditer(path.read_text()) if m.group(3)][:1]
    pub = _iso(*dated[0].groups()) if dated else None     # the first date as written; invalid fails the check
    if pub is None:
        return None
    if upd:
        changed = _iso(upd.group(1), upd.group(2), upd.group(3) or pub.year)
        if changed and not upd.group(3) and changed < pub:
            changed = _iso(upd.group(1), upd.group(2), pub.year + 1)
        if changed and changed >= pub:
            return changed.isoformat()
    return pub.isoformat()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    errors, titles, descriptions, urls, lastmod = [], [], [], [], {}
    for path in sorted(SITE.rglob('*.html')):
        rel = path.relative_to(SITE).as_posix()
        url = ORIGIN + '/' + (rel[:-10] if rel.endswith('index.html') else rel)
        metadata = Metadata()
        metadata.feed(path.read_text())
        if metadata.canonicals != [url]:
            errors.append(f'{rel}: expected one canonical URL: {url}')
        if metadata.social_urls != [url]:
            errors.append(f'{rel}: expected one og:url: {url}')
        for name, values, collected in [('title', metadata.titles, titles),
                                         ('description', metadata.descriptions, descriptions)]:
            if len(values) != 1 or not values[0].strip():
                errors.append(f'{rel}: expected one nonempty {name}')
            else:
                collected.append(values[0].strip())
        urls.append(url)
        if rel.startswith('blog-'):
            lastmod[url] = published(path)
            if lastmod[url] is None:
                errors.append(f'{rel}: no publication date found for the sitemap')
    for name, values in [('title', titles), ('description', descriptions)]:
        for value, count in Counter(values).items():
            if count > 1:
                errors.append(f'duplicate {name}: {value}')
    if (SITE / 'CNAME').read_text().strip() != 'morletdb.com':
        errors.append('CNAME does not match SEO origin')
    if not urls:
        errors.append('no public HTML pages found')
    if lastmod and all(lastmod.values()):
        lastmod[ORIGIN + '/blog.html'] = max(lastmod.values())          # the index changes with its newest post
    tree = ET.Element('urlset', xmlns='http://www.sitemaps.org/schemas/sitemap/0.9')
    for url in urls:
        entry = ET.SubElement(tree, 'url')
        ET.SubElement(entry, 'loc').text = url
        if lastmod.get(url):
            ET.SubElement(entry, 'lastmod').text = lastmod[url]
    ET.indent(tree, space='  ')
    outputs = {
        'sitemap.xml': '<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(tree, encoding='unicode') + '\n',
        'robots.txt': f'User-agent: *\nAllow: /\n\nSitemap: {ORIGIN}/sitemap.xml\n',
    }
    if not errors:
        for name, expected in outputs.items():
            path = SITE / name
            if args.check:
                if not path.exists() or path.read_text() != expected:
                    errors.append(f'{name} is stale: run python3 tools/site_seo.py')
            else:
                path.write_text(expected)
    if errors:
        print('\n'.join(errors), file=sys.stderr)
        return 1
    print(f'SEO: {len(urls)} pages, canonical/social URLs, unique metadata and crawl files OK')
    return 0


if __name__ == '__main__':
    sys.exit(main())
