<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { preferredScrollBehavior } from './theme';

  interface Props {
    retentionMinutes?: number;
    maxRetentionMinutes?: number;
    onBack: () => void;
  }

  let { retentionMinutes = 60, maxRetentionMinutes = 240, onBack }: Props = $props();

  const REPO_BASE = 'https://github.com/lagraviereScience/tiktokYoutubeDownloader';
  const sectionIds = [
    'privacy-notice',
    'cookies-storage',
    'global-rights',
    'about-project',
    'open-source',
    'accessibility'
  ];

  let headingEl = $state<HTMLHeadingElement | null>(null);
  let activeSection = $state('privacy-notice');
  let observer: IntersectionObserver | null = null;

  onMount(() => {
    const hash = window.location.hash.slice(1);
    if (hash && sectionIds.includes(hash)) {
      activeSection = hash;
      const target = document.getElementById(hash);
      if (target) {
        target.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'start' });
        target.focus({ preventScroll: true });
      }
    } else {
      headingEl?.focus({ preventScroll: true });
    }

    if (typeof IntersectionObserver !== 'undefined') {
      const visibleIds = new Set<string>();
      observer = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (entry.isIntersecting) visibleIds.add(entry.target.id);
            else visibleIds.delete(entry.target.id);
          }
          const nearBottom =
            window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 4;
          if (nearBottom) {
            activeSection = sectionIds[sectionIds.length - 1];
          } else {
            const first = sectionIds.find((id) => visibleIds.has(id));
            if (first) activeSection = first;
          }
        },
        { rootMargin: '-15% 0px -65% 0px', threshold: 0 }
      );
      for (const id of sectionIds) {
        const el = document.getElementById(id);
        if (el) observer.observe(el);
      }
    }
    const handleScroll = () => {
      if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 4) {
        activeSection = sectionIds[sectionIds.length - 1];
      }
    };
    window.addEventListener('scroll', handleScroll, { passive: true });
    return () => window.removeEventListener('scroll', handleScroll);
  });

  onDestroy(() => {
    observer?.disconnect();
  });

  function jumpTo(event: MouseEvent, id: string) {
    event.preventDefault();
    activeSection = id;
    window.history.replaceState(null, '', `#${id}`);
    const target = document.getElementById(id);
    if (target) {
      target.scrollIntoView({ behavior: preferredScrollBehavior(), block: 'start' });
      target.focus({ preventScroll: true });
    }
  }

  interface SoftwareRow {
    name: string;
    version: string;
    purpose: string;
    url: string;
    license: string;
    licenseUrl: string;
  }

  const softwareGroups: { title: string; items: SoftwareRow[] }[] = [
    {
      title: 'Languages & Runtimes',
      items: [
        { name: 'Rust', version: '1.82+', purpose: 'Backend & WASM language', url: 'https://www.rust-lang.org/', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/rust-lang/rust/blob/master/LICENSE-MIT' },
        { name: 'WebAssembly', version: 'Core 2.0', purpose: 'Client-side validation runtime', url: 'https://webassembly.org/', license: 'W3C Software', licenseUrl: 'https://www.w3.org/copyright/software-license-2023/' },
        { name: 'Node.js', version: '20.19.2', purpose: 'JS runtime for yt-dlp & Vite build', url: 'https://nodejs.org/', license: 'MIT', licenseUrl: 'https://github.com/nodejs/node/blob/v20.19.2/LICENSE' },
        { name: 'Python', version: '3.13.5', purpose: 'Runtime for yt-dlp binary', url: 'https://www.python.org/', license: 'PSF-2.0', licenseUrl: 'https://docs.python.org/3.13/license.html' },
        { name: 'TypeScript', version: '5.7.0', purpose: 'Frontend static typing', url: 'https://www.typescriptlang.org/', license: 'Apache-2.0', licenseUrl: 'https://github.com/microsoft/TypeScript/blob/main/LICENSE.txt' }
      ]
    },
    {
      title: 'Video & Audio Tools',
      items: [
        { name: 'yt-dlp', version: '2026.12.12', purpose: 'Video & playlist extraction', url: 'https://github.com/yt-dlp/yt-dlp', license: 'Unlicense', licenseUrl: 'https://github.com/yt-dlp/yt-dlp/blob/2026.12.12/LICENSE' },
        { name: 'FFmpeg', version: '7.1.6 (Debian)', purpose: 'MP4 remux, transcode, NVENC / x264', url: 'https://ffmpeg.org/', license: 'GPL-3.0-or-later', licenseUrl: 'https://www.gnu.org/licenses/gpl-3.0.html' },
        { name: 'x264', version: '0.164', purpose: 'CPU H.264 encoder fallback (via FFmpeg)', url: 'https://www.videolan.org/developers/x264.html', license: 'GPL-2.0-or-later', licenseUrl: 'https://www.gnu.org/licenses/old-licenses/gpl-2.0.html' }
      ]
    },
    {
      title: 'Frontend Frameworks & Fonts',
      items: [
        { name: 'Svelte', version: '5.20.0', purpose: 'Reactive UI framework', url: 'https://svelte.dev/', license: 'MIT', licenseUrl: 'https://github.com/sveltejs/svelte/blob/main/LICENSE.md' },
        { name: 'Vite', version: '6.2.0', purpose: 'Frontend bundler', url: 'https://vite.dev/', license: 'MIT', licenseUrl: 'https://github.com/vitejs/vite/blob/main/LICENSE' },
        { name: 'wasm-pack', version: '0.13.1', purpose: 'Rust-to-WASM ES module builder', url: 'https://rustwasm.github.io/wasm-pack/', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/rustwasm/wasm-pack/blob/master/LICENSE-MIT' },
        { name: '@fontsource/archivo', version: '5.1.0', purpose: 'Self-hosted display font', url: 'https://fontsource.org/fonts/archivo', license: 'OFL-1.1', licenseUrl: 'https://github.com/fontsource/font-files/blob/main/fonts/google/archivo/LICENSE' },
        { name: '@fontsource/public-sans', version: '5.1.0', purpose: 'Self-hosted UI font', url: 'https://fontsource.org/fonts/public-sans', license: 'OFL-1.1', licenseUrl: 'https://github.com/fontsource/font-files/blob/main/fonts/google/public-sans/LICENSE' },
        { name: '@fontsource/jetbrains-mono', version: '5.1.0', purpose: 'Self-hosted monospace font', url: 'https://fontsource.org/fonts/jetbrains-mono', license: 'OFL-1.1', licenseUrl: 'https://github.com/fontsource/font-files/blob/main/fonts/google/jetbrains-mono/LICENSE' }
      ]
    },
    {
      title: 'Direct Backend Rust Crates',
      items: [
        { name: 'axum', version: '0.8.9', purpose: 'Async HTTP & SSE server', url: 'https://github.com/tokio-rs/axum', license: 'MIT', licenseUrl: 'https://github.com/tokio-rs/axum/blob/main/LICENSE' },
        { name: 'tokio', version: '1.55.0', purpose: 'Async runtime & semaphores', url: 'https://github.com/tokio-rs/tokio', license: 'MIT', licenseUrl: 'https://github.com/tokio-rs/tokio/blob/master/LICENSE' },
        { name: 'tokio-util', version: '0.7.20', purpose: 'Cancellation tokens & IO streams', url: 'https://github.com/tokio-rs/tokio', license: 'MIT', licenseUrl: 'https://github.com/tokio-rs/tokio/blob/master/LICENSE' },
        { name: 'rusqlite', version: '0.32.1', purpose: 'Embedded SQLite (bundled WAL)', url: 'https://github.com/rusqlite/rusqlite', license: 'MIT', licenseUrl: 'https://github.com/rusqlite/rusqlite/blob/master/LICENSE' },
        { name: 'reqwest', version: '0.12.28', purpose: 'HTTP client (Invidious & healthcheck)', url: 'https://github.com/seanmonstar/reqwest', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/seanmonstar/reqwest/blob/master/LICENSE-MIT' },
        { name: 'serde', version: '1.0.230', purpose: 'Serialization framework', url: 'https://github.com/serde-rs/serde', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/serde-rs/serde/blob/master/LICENSE-MIT' },
        { name: 'serde_json', version: '1.0.157', purpose: 'JSON encoding & decoding', url: 'https://github.com/serde-rs/json', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/serde-rs/json/blob/master/LICENSE-MIT' },
        { name: 'url', version: '2.5.9', purpose: 'Strict URL parsing & validation', url: 'https://github.com/servo/rust-url', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/servo/rust-url/blob/main/LICENSE-MIT' },
        { name: 'uuid', version: '1.30.0', purpose: 'Random v4 job identifiers', url: 'https://github.com/uuid-rs/uuid', license: 'Apache-2.0 OR MIT', licenseUrl: 'https://github.com/uuid-rs/uuid/blob/main/LICENSE-MIT' },
        { name: 'zip', version: '2.6.1', purpose: 'ZIP64 multi-video packager', url: 'https://github.com/zip-rs/zip2', license: 'MIT', licenseUrl: 'https://github.com/zip-rs/zip2/blob/master/LICENSE' },
        { name: 'tower-http', version: '0.6.11', purpose: 'Static assets & security headers', url: 'https://github.com/tower-rs/tower-http', license: 'MIT', licenseUrl: 'https://github.com/tower-rs/tower-http/blob/master/LICENSE' },
        { name: 'tracing / subscriber', version: '0.1.45 / 0.3.24', purpose: 'Structured logging', url: 'https://github.com/tokio-rs/tracing', license: 'MIT', licenseUrl: 'https://github.com/tokio-rs/tracing/blob/master/LICENSE' },
        { name: 'chrono', version: '0.4.46', purpose: 'Retention timestamps', url: 'https://github.com/chronotope/chrono', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/chronotope/chrono/blob/main/LICENSE.txt' },
        { name: 'rand', version: '0.8.8 / 0.10.5', purpose: 'CSPRNG download tokens', url: 'https://github.com/rust-random/rand', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/rust-random/rand/blob/master/LICENSE-MIT' },
        { name: 'wasm-bindgen', version: '0.2.131', purpose: 'Rust-to-JS WASM bindings', url: 'https://github.com/wasm-bindgen/wasm-bindgen', license: 'MIT OR Apache-2.0', licenseUrl: 'https://github.com/wasm-bindgen/wasm-bindgen/blob/main/LICENSE-MIT' }
      ]
    }
  ];
</script>

<article class="legal-page" aria-labelledby="legal-heading">
  <div class="legal-topbar">
    <button type="button" class="btn-ghost" onclick={onBack}>
      <span aria-hidden="true">←</span> Back to Downloader
    </button>
    <span class="updated mono">Last audited: <time datetime="2026-12-26">2026-12-26</time></span>
  </div>

  <header class="legal-header">
    <h1 id="legal-heading" bind:this={headingEl} tabindex="-1">Privacy &amp; Legal</h1>
    <p class="legal-summary">
      TYDL does not require user accounts and does not use advertising or analytics cookies.
      Limited technical information — including IP addresses for rate limiting and security,
      reverse-proxy access logs, and temporary job metadata and media files — is processed
      to operate and protect the service.
    </p>

    <nav class="jump-nav" aria-label="Legal page sections">
      <a href="#privacy-notice" aria-current={activeSection === 'privacy-notice' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'privacy-notice')}>Privacy Notice</a>
      <a href="#cookies-storage" aria-current={activeSection === 'cookies-storage' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'cookies-storage')}>Cookies &amp; Storage</a>
      <a href="#global-rights" aria-current={activeSection === 'global-rights' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'global-rights')}>Global Rights</a>
      <a href="#about-project" aria-current={activeSection === 'about-project' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'about-project')}>About This Project</a>
      <a href="#open-source" aria-current={activeSection === 'open-source' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'open-source')}>Open-Source Licenses</a>
      <a href="#accessibility" aria-current={activeSection === 'accessibility' ? 'location' : undefined} onclick={(e) => jumpTo(e, 'accessibility')}>Accessibility</a>
    </nav>
  </header>

  <section id="privacy-notice" class="legal-card" tabindex="-1">
    <h2>1. Privacy Notice</h2>

    <div class="subsection">
      <h3>A. Who operates TYDL?</h3>
      <p>
        Operator identity details are placeholders pending confirmation by the site owner prior to formal publication:
      </p>
      <ul class="detail-list">
        <li><strong>Operator / Controller:</strong> <span class="placeholder mono">[OPERATOR NAME / LEGAL ENTITY]</span></li>
        <li><strong>Country of establishment:</strong> <span class="placeholder mono">[COUNTRY / ADDRESS]</span></li>
        <li><strong>Privacy contact:</strong> <span class="placeholder mono">[PRIVACY CONTACT EMAIL]</span></li>
        <li><strong>Data Protection Officer:</strong> <span class="placeholder mono">[NOT APPOINTED / DPO CONTACT IF REQUIRED]</span></li>
      </ul>
    </div>

    <div class="subsection">
      <h3>B. What information is processed</h3>
      <div class="table-wrap" role="region" aria-labelledby="tbl-processed-cap" tabindex="0">
        <table>
          <caption id="tbl-processed-cap" class="sr-only">Categories of information processed by TYDL</caption>
          <thead>
            <tr>
              <th scope="col">Data category</th>
              <th scope="col">Processed?</th>
              <th scope="col">How TYDL handles it</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row">Accounts, names, emails</th>
              <td>No</td>
              <td>TYDL has no login, registration, or user profile system.</td>
            </tr>
            <tr>
              <th scope="row">IP addresses</th>
              <td>Yes</td>
              <td>Processed in memory for per-IP rate limiting, by CrowdSec intrusion prevention, and recorded in Traefik reverse-proxy access logs.</td>
            </tr>
            <tr>
              <th scope="row">Request metadata</th>
              <td>Yes</td>
              <td>Traefik logs request timestamp, method, path, query string (including temporary download tokens on job URLs), status code, and <code>User-Agent</code>.</td>
            </tr>
            <tr>
              <th scope="row">Submitted URLs</th>
              <td>Temporarily</td>
              <td>Validated client-side via WASM and sent to the backend to resolve and download media. Stored temporarily in local SQLite (<code>job_items.source_url</code>) until job expiry or deletion; excluded from public API JSON and application logs.</td>
            </tr>
            <tr>
              <th scope="row">Job metadata &amp; titles</th>
              <td>Temporarily</td>
              <td>Stored in local SQLite (<code>/data/tydl.sqlite3</code>) to track progress, filenames, encoder mode, and expiry deadlines.</td>
            </tr>
            <tr>
              <th scope="row">Downloaded &amp; MP4/ZIP files</th>
              <td>Temporarily</td>
              <td>Stored under <code>/data/jobs/&lt;job-id&gt;/</code> outside the Git repository until expiration or cancellation.</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div class="subsection">
      <h3>C. Why information is processed</h3>
      <p>
        Processing is limited strictly to providing the requested video-download service,
        managing asynchronous jobs and progress updates, enforcing rate limits, preventing
        abuse (CrowdSec), maintaining security, and diagnosing operational errors. TYDL does
        <strong>not</strong> sell personal data, share viewing history with advertisers, or
        perform behavioral profiling.
      </p>
    </div>

    <div class="subsection">
      <h3>D. Verified retention periods</h3>
      <div class="table-wrap" role="region" aria-labelledby="tbl-retention-cap" tabindex="0">
        <table>
          <caption id="tbl-retention-cap" class="sr-only">Verified retention periods per storage layer</caption>
          <thead>
            <tr>
              <th scope="col">Store / Artifact</th>
              <th scope="col">Verified retention</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row">Media, compressed MP4s, ZIPs, temp files</th>
              <td><strong>{retentionMinutes} minutes</strong> default; repeatedly extended by +{retentionMinutes} min while an active download stream is in flight, capped at <strong>{maxRetentionMinutes} min</strong> from job creation. On user cancel, media directories are deleted immediately and metadata expires in <strong>5 min</strong>. Swept every 60 seconds; orphan folders removed on restart.</td>
            </tr>
            <tr>
              <th scope="row">SQLite job metadata records</th>
              <td>Deleted together with their expired job directory during the 60-second background sweep.</td>
            </tr>
            <tr>
              <th scope="row">In-memory rate limiter (IPs)</th>
              <td>Sliding <strong>60-second</strong> window (capped at 10,000 keys, pruned every 30 seconds).</td>
            </tr>
            <tr>
              <th scope="row">TYDL container logs</th>
              <td>Docker <code>json-file</code> rotation: max <strong>10 MB × 3 files</strong> (30 MB total).</td>
            </tr>
            <tr>
              <th scope="row">Traefik access logs</th>
              <td>Rotated daily as compressed <code>.gz</code> files; <strong>~32 days</strong> retained on the host at audit time.</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div class="subsection">
      <h3>E. Third-party services &amp; international transfers</h3>
      <p>
        TYDL loads <strong>no</strong> external fonts, CDNs, analytics, or third-party scripts
        in your browser. On the server side, processing a link causes the backend to contact
        <strong>YouTube</strong> (Google), <strong>TikTok</strong>, and optionally the host
        <strong>Invidious</strong> instance (<code>invidious:3000</code> / <code>youtube.kouskous.stream</code>).
        Those upstream platforms receive the <strong>TYDL server's</strong> network request and
        IP address — not your browser's direct connection — and may process data internationally
        under their own privacy policies.
      </p>
    </div>

    <div class="subsection">
      <h3>F. Security safeguards</h3>
      <p>
        HTTPS/TLS with HSTS, strict Content Security Policy (<code>script-src 'self' 'wasm-unsafe-eval'</code>),
        non-root read-only container with <code>cap_drop: ALL</code>, zero shell execution,
        FFmpeg <code>-protocol_whitelist file,pipe</code>, constant-time 256-bit download tokens,
        and CrowdSec intrusion prevention.
      </p>
    </div>
  </section>

  <section id="cookies-storage" class="legal-card" tabindex="-1">
    <h2>2. Cookies &amp; Browser Storage</h2>
    <p>
      <strong>HTTP cookies:</strong> TYDL sets <strong>zero cookies</strong>.
      It uses only minimal browser storage strictly necessary for the service or user-selected appearance:
    </p>
    <div class="table-wrap" role="region" aria-labelledby="tbl-storage-cap" tabindex="0">
      <table>
        <caption id="tbl-storage-cap" class="sr-only">Browser storage keys used by TYDL</caption>
        <thead>
          <tr>
            <th scope="col">Key</th>
            <th scope="col">Storage</th>
            <th scope="col">Purpose</th>
            <th scope="col">Persistence</th>
            <th scope="col">Classification</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <th scope="row" class="mono">tydl_appearance_mode</th>
            <td>localStorage</td>
            <td>Remembers your chosen Light or Dark mode</td>
            <td>Until cleared</td>
            <td>User preference (optional)</td>
          </tr>
          <tr>
            <th scope="row" class="mono">tydl_color_theme</th>
            <td>localStorage</td>
            <td>Remembers your chosen color theme</td>
            <td>Until cleared</td>
            <td>User preference (optional)</td>
          </tr>
          <tr>
            <th scope="row" class="mono">tydl_active_job</th>
            <td>sessionStorage</td>
            <td>Reconnects to an active download across reloads</td>
            <td>Tab session</td>
            <td>Strictly necessary</td>
          </tr>
        </tbody>
      </table>
    </div>
    <p class="small-note">
      Under EU ePrivacy Art. 5(3), German TDDDG §25(2), French CNIL guidance, and the UK
      Data (Use and Access) Act 2025 (April 2026 ICO Storage and Access Technologies guidance),
      strictly necessary storage and user-requested appearance preferences do not require a
      consent banner. You can clear these entries at any time in your browser settings.
    </p>
  </section>

  <section id="global-rights" class="legal-card" tabindex="-1">
    <h2>3. Regional &amp; Global Privacy Rights</h2>
    <p>
      Depending on your location and whether a specific statute applies to TYDL, you may have
      rights such as access, rectification, erasure, restriction, portability, objection,
      withdrawal of consent, appeal, or lodging a complaint with your supervisory authority.
      TYDL does not sell or share personal data for targeted advertising.
    </p>
    <details class="legal-details">
      <summary>Summary of researched legal frameworks (worldwide)</summary>
      <ul class="detail-list">
        <li><strong>EU / EEA (GDPR &amp; ePrivacy):</strong> Covers all 27 EU Member States plus Iceland, Liechtenstein, and Norway (e.g., German TDDDG §25, French CNIL rules, Spanish LSSI, Italian Privacy Code).</li>
        <li><strong>United Kingdom &amp; Switzerland:</strong> UK GDPR, Data Protection Act 2018, Data (Use and Access) Act 2025, and April 2026 ICO SAT guidance; Swiss revFADP.</li>
        <li><strong>Other European jurisdictions:</strong> 19 non-EU/EEA states (incl. Albania, Andorra, Georgia, Moldova, Monaco, North Macedonia, Serbia, Turkey KVKK, Ukraine, and Convention 108/108+).</li>
        <li><strong>United States:</strong> Federal FTC Act §5, COPPA, ECPA, plus all 50 states and D.C. (20+ comprehensive statutes active through 2026 including CA CCPA/CPRA, VA, CO, CT, UT, TX, OR, DE, IA, NE, NH, NJ, TN, MN, MD, IN, KY, RI — generally threshold-dependent).</li>
        <li><strong>Canada:</strong> Federal PIPEDA (Bill C-27 did not pass), Quebec Law 25, Alberta &amp; BC PIPA, and remaining provinces/territories.</li>
        <li><strong>Rest of World:</strong> Latin America &amp; Caribbean (Brazil LGPD, Argentina, Chile Law 21,719 eff. Oct 2027, Mexico), Asia (China PIPL, India DPDP Rules 2025 phased to May 2027, Japan APPI, South Korea PIPA, Singapore PDPA, Vietnam Law 91/2025/QH15 eff. Jan 2026, Indonesia GR 33/2026 eff. Jan 2027), Middle East (Saudi PDPL, UAE, Israel Amend. 13, Qatar), Africa (South Africa POPIA, Nigeria NDPA, Kenya DPA), and Oceania (Australia Privacy Act 2024–2026 reforms, New Zealand Privacy Act 2020).</li>
      </ul>
      <p class="small-note">
        Full country-by-country tables and primary legislative citations:
        <a href={`${REPO_BASE}/tree/main/docs/privacy-research`} target="_blank" rel="noopener noreferrer">docs/privacy-research/<span class="sr-only"> (opens in a new tab)</span></a>.
      </p>
    </details>
    <p class="small-note disclaimer">
      This notice is provided for transparency and research purposes only. It is not legal
      advice and does not certify universal compliance across every jurisdiction.
    </p>
  </section>

  <section id="about-project" class="legal-card" tabindex="-1">
    <h2>4. About This Project</h2>
    <p>
      TYDL is an original software project developed specifically for its purpose. Based on
      the repository history (initial commit <code>e9fa182</code> through the current release),
      its application code was written independently and the project is <strong>not</strong> a
      fork of another downloader application.
    </p>
    <p class="small-note">
      Original TYDL code is licensed under the MIT License and builds upon third-party
      open-source languages, libraries, self-hosted fonts, and external media tools listed
      below. All upstream projects remain owned by their respective authors and communities.
    </p>
  </section>

  <section id="open-source" class="legal-card" tabindex="-1">
    <h2>5. Open-Source Software &amp; Acknowledgements</h2>
    <p>
      TYDL is made possible by the free and open-source ecosystem. Principal components used
      to build and operate this deployment are listed below; the complete inventory
      (203 direct and transitive Rust crates, frontend tools, bundled binaries, and 312 Debian
      runtime packages — 528 SBOM entries / 525 unique components) is available in
      <a href={`${REPO_BASE}/blob/main/docs/THIRD-PARTY-LICENSES.md`} target="_blank" rel="noopener noreferrer">THIRD-PARTY-LICENSES.md<span class="sr-only"> (opens in a new tab)</span></a>
      and the machine-readable
      <a href={`${REPO_BASE}/blob/main/docs/sbom.cdx.json`} target="_blank" rel="noopener noreferrer">CycloneDX 1.5 SBOM<span class="sr-only"> (opens in a new tab)</span></a>.
    </p>

    {#each softwareGroups as group, gIdx (group.title)}
      <div class="group-block">
        <h3>{group.title}</h3>
        <div class="table-wrap" role="region" aria-labelledby={`tbl-oss-${gIdx}`} tabindex="0">
          <table>
            <caption id={`tbl-oss-${gIdx}`} class="sr-only">{group.title} used by TYDL</caption>
            <thead>
              <tr>
                <th scope="col">Software</th>
                <th scope="col">Version</th>
                <th scope="col">Purpose</th>
                <th scope="col">License</th>
              </tr>
            </thead>
            <tbody>
              {#each group.items as item (item.name)}
                <tr>
                  <th scope="row">
                    <a href={item.url} target="_blank" rel="noopener noreferrer">
                      {item.name}<span class="sr-only"> (opens in a new tab)</span>
                    </a>
                  </th>
                  <td class="mono">{item.version}</td>
                  <td>{item.purpose}</td>
                  <td>
                    <a href={item.licenseUrl} target="_blank" rel="noopener noreferrer" class="mono">
                      {item.license}{#if item.name === 'FFmpeg'}<span aria-hidden="true">*</span>{/if}<span class="sr-only"> license for {item.name} (opens in a new tab)</span>
                    </a>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/each}

    <p id="ffmpeg-license-note" class="small-note" tabindex="-1">
      * <strong>FFmpeg licensing note:</strong> The deployed Debian 13 (Trixie) binary
      (<code>ffmpeg 7:7.1.6-0+deb13u1</code>, default <code>libavcodec61</code>/<code>libavfilter10</code>)
      is compiled with <code>--enable-gpl</code> and without <code>--enable-nonfree</code>.
      Because it links GNU <code>libcdio</code> (<code>GPL-3.0-or-later</code>) alongside
      GPLv2+ components, TYDL conservatively identifies the packaged binary as
      <code>GPL-3.0-or-later</code>. TYDL invokes FFmpeg strictly as an external subprocess
      and preserves Debian copyright notices under <code>/usr/share/doc/*/copyright</code>.
    </p>
  </section>

  <section id="accessibility" class="legal-card" tabindex="-1">
    <h2>6. Accessibility Statement</h2>
    <p>
      <strong>Target standard:</strong> TYDL targets conformance with the
      <a href="https://www.w3.org/TR/WCAG22/" target="_blank" rel="noopener noreferrer">W3C Web Content Accessibility Guidelines (WCAG) 2.2 Level AA<span class="sr-only"> (opens in a new tab)</span></a>,
      with selected Level AAA enhancements (7:1 primary text contrast, reduced-motion
      scrolling, and 44 px coarse-pointer touch targets).
    </p>
    <div class="subsection">
      <h3>What has been tested</h3>
      <ul class="detail-list">
        <li>Automated <strong>axe-core</strong> checks across Basic, Advanced, Audio Only, invalid-input, progress, and Privacy &amp; Legal views.</li>
        <li>Automated WCAG contrast calculation across all <strong>14 Light/Dark × color theme combinations</strong> (text, controls, borders, focus rings, disabled states, and progress bars).</li>
        <li>Keyboard-only navigation, focus management, skip-to-content link, WAI-ARIA APG tabs/switch/radiogroup/progressbar semantics, and Chromium Accessibility Tree inspection.</li>
        <li>Responsive reflow down to 320 CSS px (400% zoom equivalent), text-spacing overrides, <code>prefers-reduced-motion</code>, and <code>forced-colors: active</code> styles.</li>
      </ul>
    </div>
    <div class="subsection">
      <h3>Known limitations &amp; status</h3>
      <ul class="detail-list">
        <li><strong>Partial conformance note:</strong> Interactive speech testing with NVDA, JAWS, VoiceOver, and Orca has not yet been completed inside this headless server environment.</li>
        <li><strong>Third-party media &amp; external pages:</strong> Downloaded TikTok/YouTube videos and linked upstream websites are authored by third parties and outside TYDL's control.</li>
        <li><strong>Operator contact placeholder:</strong> Formal contact details below must be filled in by the site owner prior to public compliance claims.</li>
      </ul>
    </div>
    <p class="small-note">
      Full evaluation report:
      <a href={`${REPO_BASE}/blob/main/docs/accessibility/ACCESSIBILITY_AUDIT.md`} target="_blank" rel="noopener noreferrer">docs/accessibility/ACCESSIBILITY_AUDIT.md<span class="sr-only"> (opens in a new tab)</span></a>.
      To report an accessibility barrier, contact <span class="placeholder mono">[ACCESSIBILITY CONTACT EMAIL]</span>.
    </p>
  </section>
</article>

<style>
  .legal-page {
    display: flex;
    flex-direction: column;
    gap: 1.25rem;
  }

  .legal-topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    flex-wrap: wrap;
  }

  .updated {
    font-size: 0.75rem;
    color: var(--color-text-subtle);
  }

  .legal-header {
    display: flex;
    flex-direction: column;
    gap: 0.65rem;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: clamp(1.625rem, 3vw, 2rem);
    font-weight: 700;
    letter-spacing: -0.025em;
    color: var(--color-text);
  }

  .legal-summary {
    margin: 0;
    max-width: 68ch;
    font-size: 0.9375rem;
    line-height: 1.55;
    color: var(--color-text-secondary);
  }

  .jump-nav {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    padding-top: 0.35rem;
  }

  .jump-nav a {
    display: inline-flex;
    align-items: center;
    min-height: 36px;
    padding: 0.3rem 0.65rem;
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-chip);
    background: var(--color-surface);
    color: var(--color-text-secondary);
    font-size: 0.78rem;
    font-weight: 500;
    text-decoration: none;
    transition: border-color 150ms var(--ease-out-expo), color 150ms var(--ease-out-expo);
  }

  .jump-nav a:hover,
  .jump-nav a[aria-current='location'] {
    border-color: var(--color-accent-strong);
    color: var(--color-accent-text);
    background: var(--color-accent-soft);
  }

  .jump-nav a[aria-current='location'] {
    font-weight: 600;
    box-shadow: inset 0 -2px 0 var(--color-accent-strong);
  }

  .legal-card {
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sheet);
    background: var(--color-surface);
    box-shadow: var(--shadow-sheet);
    padding: clamp(1.1rem, 2.8vw, 1.5rem);
    display: flex;
    flex-direction: column;
    gap: 0.95rem;
    scroll-margin-top: 1rem;
  }

  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 1.125rem;
    font-weight: 700;
    letter-spacing: -0.015em;
    color: var(--color-text);
  }

  h3 {
    margin: 0 0 0.4rem;
    font-size: 0.875rem;
    font-weight: 600;
    color: var(--color-text);
  }

  p {
    margin: 0;
    font-size: 0.875rem;
    line-height: 1.6;
    color: var(--color-text-secondary);
  }

  .subsection {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }

  .group-block {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }

  .detail-list {
    margin: 0;
    padding-left: 1.2rem;
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    font-size: 0.84rem;
    line-height: 1.5;
    color: var(--color-text-secondary);
  }

  .placeholder {
    padding: 0.05rem 0.35rem;
    border-radius: 4px;
    background: var(--color-warning-soft);
    border: 1px solid var(--color-warning-border);
    color: var(--color-warning-text);
    font-size: 0.78rem;
  }

  .table-wrap {
    overflow-x: auto;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-control);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.8125rem;
    text-align: left;
  }

  thead {
    background: var(--color-surface-secondary);
  }

  th {
    padding: 0.5rem 0.7rem;
    font-weight: 600;
    color: var(--color-text);
    border-bottom: 1px solid var(--color-border);
    white-space: nowrap;
  }

  td {
    padding: 0.5rem 0.7rem;
    color: var(--color-text-secondary);
    border-bottom: 1px solid var(--color-divider);
    vertical-align: top;
  }

  tbody th {
    padding: 0.5rem 0.7rem;
    font-weight: 600;
    color: var(--color-text);
    border-bottom: 1px solid var(--color-divider);
    vertical-align: top;
    text-align: left;
  }

  tr:last-child td,
  tr:last-child th {
    border-bottom: 0;
  }

  .legal-card a {
    color: var(--color-accent-text);
    text-decoration: underline;
    text-decoration-color: currentColor;
    text-underline-offset: 2px;
  }

  .legal-card a:hover {
    text-decoration-thickness: 2px;
  }

  code {
    font-family: var(--font-mono);
    font-size: 0.78rem;
    padding: 0.05rem 0.3rem;
    border-radius: 4px;
    background: var(--color-surface-secondary);
    border: 1px solid var(--color-divider);
    color: var(--color-text);
  }

  .legal-details {
    border: 1px solid var(--color-control-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-secondary);
  }

  .legal-details summary {
    cursor: pointer;
    padding: 0.75rem 0.9rem;
    font-size: 0.84375rem;
    font-weight: 600;
    color: var(--color-text);
    border-radius: var(--radius-control);
  }

  .legal-details[open] {
    padding-bottom: 0.75rem;
  }

  .legal-details[open] .detail-list,
  .legal-details[open] .small-note {
    padding-inline: 0.9rem;
  }

  .legal-details[open] summary {
    margin-bottom: 0.25rem;
  }

  .table-wrap:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  @media (pointer: coarse) {
    .jump-nav a {
      min-height: 44px;
      padding: 0.45rem 0.75rem;
    }
  }

  @media (forced-colors: active) {
    .jump-nav a[aria-current='location'] {
      border: 2px solid Highlight;
    }
  }

  .small-note {
    font-size: 0.78125rem;
    line-height: 1.5;
    color: var(--color-text-subtle);
  }

  .disclaimer {
    padding: 0.65rem 0.85rem;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-control);
    background: var(--color-surface-secondary);
    color: var(--color-text-secondary);
  }
</style>
