using System.Net;

namespace Hz46.Core.Api;

/// <summary>
/// Exceptions that mean a request got no usable answer from the network: the portable
/// <see cref="HttpRequestException"/> and <see cref="IOException"/>, and <see cref="WebException"/>.
/// Up to .NET 10, Android's <c>AndroidMessageHandler</c> threw a bare <see cref="WebException"/> for some broken
/// connections ("unexpected end of stream", e.g. a tunnel or proxy that accepts the connection and then drops it); that
/// one escaped every handler and crashed the app. Since .NET 11 (dotnet/android#11682) it wraps request failures in
/// <see cref="HttpRequestException"/>, with the <see cref="WebException"/> (or, for DNS failures and connect timeouts,
/// the Java exception) as the inner exception, so Android requests are retried and counted by the circuit breaker like
/// everywhere else (<see cref="HzResilience"/>). <see cref="WebException"/> stays accepted for anything that still
/// surfaces it, such as a response body read.
/// </summary>
internal static class TransportErrors
{
    public static bool IsTransport(Exception ex) => ex is HttpRequestException or IOException or WebException;
}
