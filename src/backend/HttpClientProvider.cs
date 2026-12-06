using System.Net.Http;

namespace Liascape;

public static class HttpClientProvider
{
    public const string UserAgent = "Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0";

    // The tests' fake servers listen on loopback: the process env LIASCAPE_TEST_MEDIA_LOOPBACK=1 (the image proxy's switch)
    // or the hermetic guard LIASCAPE_TEST_NO_NETWORK=1 (which refuses everything but loopback anyway) lets this client reach
    // it. No setting, endpoint or page can set either: they are read from the backend process's own environment, which
    // only a test's script sets. Both off (every normal run) = public addresses only.
    internal static bool LoopbackForTests =>
        Liascape.Web.ApiSecurity.MediaLoopbackForTests || Liascape.Helpers.TestNetwork.NoNetwork;

    private static readonly SocketsHttpHandler _handler = new()
    {
        AutomaticDecompression = System.Net.DecompressionMethods.All,
        // Every connect, redirects included, reaches public addresses only: a site that redirects (or resolves) to this
        // machine or the LAN is refused. No proxy: a local one would be refused by the same rule (as for /img).
        // Loopback only where a hermetic test's fake server listens (LoopbackForTests). Guard: scraper-selftest "redirect".
        UseProxy = false,
        ConnectCallback = (ctx, ct) => Liascape.Web.ApiSecurity.ConnectPublic(ctx, ct, LoopbackForTests,
            $"HTTP {ctx.InitialRequestMessage.Method} {ctx.InitialRequestMessage.RequestUri}"),
    };

    private static readonly HttpClient _client = new(_handler)
    {
        // Prefer HTTP/2 so parallel page GETs + the details POST multiplex over one connection
        // (fewer TLS handshakes / round-trips). Falls back to 1.1 if a host doesn't support it.
        DefaultRequestVersion = System.Net.HttpVersion.Version20,
        DefaultVersionPolicy = System.Net.Http.HttpVersionPolicy.RequestVersionOrLower,
    };

    public static HttpClient Client => _client;
}
