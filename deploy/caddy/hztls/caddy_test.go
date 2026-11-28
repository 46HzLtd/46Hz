// SPDX-License-Identifier: AGPL-3.0-or-later

package hztls

import (
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/caddyserver/caddy/v2"
	"github.com/caddyserver/caddy/v2/caddyconfig"
	_ "github.com/caddyserver/caddy/v2/modules/standard"
	"github.com/quic-go/quic-go/http3"
)

// freePort returns a loopback port that is free for both TCP and UDP (HTTP/3
// listens on the same number as HTTPS).
func freePort(t *testing.T) int {
	t.Helper()
	for range 20 {
		l, err := net.Listen("tcp", "127.0.0.1:0")
		if err != nil {
			t.Fatal(err)
		}
		port := l.Addr().(*net.TCPAddr).Port
		u, err := net.ListenPacket("udp", fmt.Sprintf("127.0.0.1:%d", port))
		l.Close()
		if err == nil {
			u.Close()
			return port
		}
	}
	t.Fatal("no free port")
	return 0
}

// backend records the headers of the last request Caddy proxied to it.
type backend struct {
	mu   sync.Mutex
	last http.Header
}

func (b *backend) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	b.mu.Lock()
	b.last = r.Header.Clone()
	b.mu.Unlock()
	io.WriteString(w, "ok")
}

func (b *backend) header(name string) string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.last.Get(name)
}

// TestCaddyPassesTheGroupOverHTTP1HTTP2AndHTTP3 runs Caddy v2.11.9 in this
// process with the module, bound to 127.0.0.1 with HTTP/1.1, HTTP/2 and HTTP/3
// and a certificate from its internal CA, and checks what reverse_proxy hands
// hz-server in X-Hz-Tls-Group for each protocol and key exchange.
func TestCaddyPassesTheGroupOverHTTP1HTTP2AndHTTP3(t *testing.T) {
	if testing.Short() {
		t.Skip("starts Caddy")
	}
	upstream := new(backend)
	server := httptest.NewServer(upstream)
	defer server.Close()

	httpsPort := freePort(t)
	httpPort := freePort(t)
	storage := filepath.ToSlash(t.TempDir())
	caddyfileText := fmt.Sprintf(`{
	admin off
	storage file_system %s
	local_certs
	skip_install_trust
	http_port %d
	https_port %d
	default_bind 127.0.0.1
	log {
		output discard
	}
	servers {
		protocols h1 h2 h3
	}
}

localhost {
	tls internal
	hz_tls_info
	reverse_proxy %s {
		header_up X-Hz-Http-Proto {http.request.proto}
		header_up X-Hz-Tls-Group {hz.tls.group}
	}
}
`, storage, httpPort, httpsPort, strings.TrimPrefix(server.URL, "http://"))

	cfg, warnings, err := caddyconfig.GetAdapter("caddyfile").Adapt([]byte(caddyfileText), nil)
	if err != nil {
		t.Fatalf("adapt: %v", err)
	}
	for _, w := range warnings {
		t.Logf("caddyfile warning: %s", w.Message)
	}
	if err := caddy.Load(cfg, true); err != nil {
		t.Fatalf("load: %v", err)
	}
	defer caddy.Stop()

	url := fmt.Sprintf("https://127.0.0.1:%d/api/v1/diagnosis", httpsPort)
	clientTLS := func(curves ...tls.CurveID) *tls.Config {
		// The certificate comes from Caddy's internal CA in a temporary folder.
		return &tls.Config{ServerName: "localhost", InsecureSkipVerify: true, CurvePreferences: curves}
	}
	get := func(rt http.RoundTripper) *http.Response {
		t.Helper()
		req, err := http.NewRequest(http.MethodGet, url, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Host = "localhost"
		// A visitor cannot choose the value: header_up overwrites it.
		req.Header.Set("X-Hz-Tls-Group", "VisitorChosen")
		var res *http.Response
		deadline := time.Now().Add(20 * time.Second)
		for {
			res, err = (&http.Client{Transport: rt, Timeout: 10 * time.Second}).Do(req)
			if err == nil || time.Now().After(deadline) {
				break
			}
			// The internal CA issues the certificate right after start.
			time.Sleep(250 * time.Millisecond)
		}
		if err != nil {
			t.Fatalf("request: %v", err)
		}
		io.Copy(io.Discard, res.Body)
		res.Body.Close()
		if res.StatusCode != http.StatusOK {
			t.Fatalf("status %d", res.StatusCode)
		}
		return res
	}

	for _, tc := range []struct {
		name      string
		transport func() http.RoundTripper
		proto     string
		group     string
	}{
		{
			name: "HTTP/1.1, default curves",
			transport: func() http.RoundTripper {
				cfg := clientTLS()
				cfg.NextProtos = []string{"http/1.1"}
				return &http.Transport{TLSClientConfig: cfg, TLSNextProto: map[string]func(string, *tls.Conn) http.RoundTripper{}}
			},
			proto: "HTTP/1.1",
			group: "X25519MLKEM768",
		},
		{
			name: "HTTP/1.1, X25519 only",
			transport: func() http.RoundTripper {
				cfg := clientTLS(tls.X25519)
				cfg.NextProtos = []string{"http/1.1"}
				return &http.Transport{TLSClientConfig: cfg, TLSNextProto: map[string]func(string, *tls.Conn) http.RoundTripper{}}
			},
			proto: "HTTP/1.1",
			group: "X25519",
		},
		{
			name: "HTTP/2, default curves",
			transport: func() http.RoundTripper {
				return &http.Transport{TLSClientConfig: clientTLS(), ForceAttemptHTTP2: true}
			},
			proto: "HTTP/2.0",
			group: "X25519MLKEM768",
		},
		{
			name: "HTTP/2, P-256 only",
			transport: func() http.RoundTripper {
				return &http.Transport{TLSClientConfig: clientTLS(tls.CurveP256), ForceAttemptHTTP2: true}
			},
			proto: "HTTP/2.0",
			group: "CurveP256",
		},
		{
			name:      "HTTP/3, default curves",
			transport: func() http.RoundTripper { return &http3.Transport{TLSClientConfig: clientTLS()} },
			proto:     "HTTP/3.0",
			group:     "X25519MLKEM768",
		},
		{
			name:      "HTTP/3, X25519 only",
			transport: func() http.RoundTripper { return &http3.Transport{TLSClientConfig: clientTLS(tls.X25519)} },
			proto:     "HTTP/3.0",
			group:     "X25519",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			rt := tc.transport()
			res := get(rt)
			if c, ok := rt.(interface{ Close() error }); ok {
				defer c.Close()
			} else if c, ok := rt.(interface{ CloseIdleConnections() }); ok {
				defer c.CloseIdleConnections()
			}
			if got := upstream.header("X-Hz-Http-Proto"); got != tc.proto {
				t.Errorf("X-Hz-Http-Proto %q, want %q (client saw %s)", got, tc.proto, res.Proto)
			}
			if got := upstream.header("X-Hz-Tls-Group"); got != tc.group {
				t.Errorf("X-Hz-Tls-Group %q, want %q", got, tc.group)
			}
		})
	}
}
