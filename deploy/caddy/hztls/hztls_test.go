// SPDX-License-Identifier: AGPL-3.0-or-later

package hztls

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/caddyserver/caddy/v2"
	"github.com/caddyserver/caddy/v2/caddyconfig"
	"github.com/caddyserver/caddy/v2/caddyconfig/caddyfile"
	"github.com/caddyserver/caddy/v2/modules/caddyhttp"
)

func TestGroupName(t *testing.T) {
	for _, tc := range []struct {
		state *tls.ConnectionState
		want  string
	}{
		{nil, ""},
		{&tls.ConnectionState{}, ""},
		{&tls.ConnectionState{CurveID: tls.X25519MLKEM768}, "X25519MLKEM768"},
		{&tls.ConnectionState{CurveID: tls.SecP256r1MLKEM768}, "SecP256r1MLKEM768"},
		{&tls.ConnectionState{CurveID: tls.X25519}, "X25519"},
		{&tls.ConnectionState{CurveID: tls.CurveP256}, "CurveP256"},
		{&tls.ConnectionState{CurveID: tls.CurveP384}, "CurveP384"},
	} {
		if got := GroupName(tc.state); got != tc.want {
			t.Errorf("GroupName(%+v) = %q, want %q", tc.state, got, tc.want)
		}
	}
}

// serve runs the handler on r with a fresh replacer and returns the value of
// {hz.tls.group} the next handler saw, as a header_up line expands it.
func serve(t *testing.T, r *http.Request) (string, bool) {
	t.Helper()
	repl := caddy.NewReplacer()
	if got := repl.ReplaceKnown("{"+Placeholder+"}", ""); got != "{"+Placeholder+"}" {
		t.Fatalf("an unset placeholder expanded to %q", got)
	}
	r = r.WithContext(context.WithValue(r.Context(), caddy.ReplacerCtxKey, repl))
	var seen string
	var called bool
	next := caddyhttp.HandlerFunc(func(w http.ResponseWriter, r *http.Request) error {
		called = true
		if _, known := repl.Get(Placeholder); !known {
			t.Error("the placeholder is not set")
		}
		seen = repl.ReplaceKnown("{"+Placeholder+"}", "")
		w.WriteHeader(http.StatusNoContent)
		return nil
	})
	rec := httptest.NewRecorder()
	if err := (Handler{}).ServeHTTP(rec, r, next); err != nil {
		t.Fatal(err)
	}
	if rec.Code != http.StatusNoContent {
		t.Fatalf("status %d: the request was not passed on", rec.Code)
	}
	return seen, called
}

func TestServeHTTPSetsThePlaceholderAndPassesTheRequestOn(t *testing.T) {
	r := httptest.NewRequest(http.MethodGet, "https://zetin.example/api/v1/diagnosis", nil)
	r.TLS = &tls.ConnectionState{Version: tls.VersionTLS13, CurveID: tls.X25519MLKEM768, HandshakeComplete: true}
	if got, called := serve(t, r); !called || got != "X25519MLKEM768" {
		t.Fatalf("got %q (next called: %v), want X25519MLKEM768", got, called)
	}

	// Without TLS the placeholder is known and empty, so a header_up line
	// never passes a literal "{hz.tls.group}" or a value the visitor sent.
	plain := httptest.NewRequest(http.MethodGet, "http://zetin.example/", nil)
	plain.Header.Set("X-Hz-Tls-Group", "X25519MLKEM768")
	if got, called := serve(t, plain); !called || got != "" {
		t.Fatalf("got %q (next called: %v), want empty", got, called)
	}

	// QUIC 0-RTT: the handshake is not complete yet, the group is known.
	early := httptest.NewRequest(http.MethodGet, "https://zetin.example/", nil)
	early.TLS = &tls.ConnectionState{Version: tls.VersionTLS13, CurveID: tls.X25519}
	if got, _ := serve(t, early); got != "X25519" {
		t.Fatalf("got %q, want X25519", got)
	}
}

func TestServeHTTPWithoutAReplacerStillPassesTheRequestOn(t *testing.T) {
	called := false
	next := caddyhttp.HandlerFunc(func(w http.ResponseWriter, r *http.Request) error {
		called = true
		return nil
	})
	r := httptest.NewRequest(http.MethodGet, "https://zetin.example/", nil)
	if err := (Handler{}).ServeHTTP(httptest.NewRecorder(), r, next); err != nil || !called {
		t.Fatalf("err %v, next called %v", err, called)
	}
}

func TestUnmarshalCaddyfileTakesNoArgumentsOrBlock(t *testing.T) {
	ok := caddyfile.NewTestDispenser("hz_tls_info")
	if err := new(Handler).UnmarshalCaddyfile(ok); err != nil {
		t.Fatalf("plain directive: %v", err)
	}
	for _, input := range []string{"hz_tls_info group", "hz_tls_info {\n\tgroup\n}"} {
		if err := new(Handler).UnmarshalCaddyfile(caddyfile.NewTestDispenser(input)); err == nil {
			t.Errorf("%q: want an error", input)
		}
	}
}

// handlers returns the handler names of the site route, in order, from a
// Caddyfile adapted to JSON (subroutes flattened).
func handlers(t *testing.T, caddyfileText string) []string {
	t.Helper()
	adapter := caddyconfig.GetAdapter("caddyfile")
	if adapter == nil {
		t.Fatal("no caddyfile adapter")
	}
	out, warnings, err := adapter.Adapt([]byte(strings.TrimSpace(caddyfileText)+"\n"), nil)
	if err != nil {
		t.Fatalf("adapt: %v", err)
	}
	for _, w := range warnings {
		t.Logf("warning: %s", w.Message)
	}
	var doc any
	if err := json.Unmarshal(out, &doc); err != nil {
		t.Fatal(err)
	}
	var names []string
	var walk func(v any)
	walk = func(v any) {
		switch v := v.(type) {
		case map[string]any:
			if name, ok := v["handler"].(string); ok {
				names = append(names, name)
			}
			for _, key := range []string{"apps", "http", "servers", "srv0", "routes", "handle"} {
				if child, ok := v[key]; ok {
					walk(child)
				}
			}
		case []any:
			for _, child := range v {
				walk(child)
			}
		}
	}
	walk(doc)
	return names
}

func TestTheDirectiveRunsBeforeReverseProxyWithoutAnOrderOption(t *testing.T) {
	for name, site := range map[string]string{
		"written after reverse_proxy": `
zetin.example {
	reverse_proxy 127.0.0.1:4646 {
		header_up X-Hz-Tls-Group {hz.tls.group}
	}
	hz_tls_info
}`,
		"reverse_proxy inside handle": `
zetin.example {
	handle /api/* {
		reverse_proxy 127.0.0.1:4646 {
			header_up X-Hz-Tls-Group {hz.tls.group}
		}
	}
	header X-Example 1
	hz_tls_info
}`,
	} {
		got := strings.Join(handlers(t, site), " ")
		info := strings.Index(got, "hz_tls_info")
		proxy := strings.Index(got, "reverse_proxy")
		if info < 0 || proxy < 0 || info > proxy {
			t.Errorf("%s: handlers %q, want hz_tls_info before reverse_proxy", name, got)
		}
		if strings.Index(got, "headers") >= 0 && strings.Index(got, "headers") < info {
			t.Errorf("%s: handlers %q, want hz_tls_info first", name, got)
		}
	}
}
