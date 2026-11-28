using System.Net;
using Microsoft.Extensions.Http.Resilience;
using Polly;
using Polly.Timeout;

namespace Hz46.Core.Api;

/// <summary>Resilience settings of the API HttpClient (spec §2: retry idempotent GETs only, circuit breaker,
/// timeouts).</summary>
public sealed class HzResilienceOptions
{
    /// <summary>Extra attempts for GET/HEAD after a transient failure (5xx, 408, connection error, attempt timeout).
    /// <c>RATE_LIMITED</c> is never retried automatically: it reaches the UI with its <c>Retry-After</c>.</summary>
    public int MaxGetRetries { get; init; } = 2;

    public TimeSpan RetryBaseDelay { get; init; } = TimeSpan.FromMilliseconds(400);

    /// <summary>One attempt (letter preview runs the AI pipeline server side, so this is generous). <see cref="HzApiClient"/>
    /// also gives reading a response's body this long once its headers arrived (the pipeline's timeouts end there).</summary>
    public TimeSpan AttemptTimeout { get; init; } = TimeSpan.FromSeconds(45);

    /// <summary>All attempts together (until the headers arrive; <see cref="HzApiClient"/> holds a request to it as well,
    /// with or without the pipeline).</summary>
    public TimeSpan TotalTimeout { get; init; } = TimeSpan.FromSeconds(90);

    public double CircuitFailureRatio { get; init; } = 0.5;

    public int CircuitMinimumThroughput { get; init; } = 8;

    public TimeSpan CircuitSamplingDuration { get; init; } = TimeSpan.FromSeconds(30);

    public TimeSpan CircuitBreakDuration { get; init; } = TimeSpan.FromSeconds(15);
}

/// <summary>Builds the API pipeline: total timeout → retry (GET/HEAD only) → circuit breaker → attempt timeout.</summary>
public static class HzResilience
{
    public const string PipelineName = "hz-api";

    /// <summary>Adds the strategies to <paramref name="builder"/> (used by the DI registration).</summary>
    public static void Configure(ResiliencePipelineBuilder<HttpResponseMessage> builder, HzResilienceOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(builder);
        options ??= new HzResilienceOptions();

        builder.AddTimeout(options.TotalTimeout);

        if (options.MaxGetRetries > 0)
        {
            var retry = new HttpRetryStrategyOptions
            {
                MaxRetryAttempts = options.MaxGetRetries,
                Delay = options.RetryBaseDelay,
                BackoffType = DelayBackoffType.Exponential,
                UseJitter = true,
                ShouldRetryAfterHeader = false,
                ShouldHandle = args => ValueTask.FromResult(IsTransient(args.Outcome)),
            };
            // Only idempotent reads are retried: a POST/PATCH/DELETE may already have taken effect.
            retry.DisableForUnsafeHttpMethods();
            builder.AddRetry(retry);
        }

        builder.AddCircuitBreaker(new HttpCircuitBreakerStrategyOptions
        {
            FailureRatio = options.CircuitFailureRatio,
            MinimumThroughput = options.CircuitMinimumThroughput,
            SamplingDuration = options.CircuitSamplingDuration,
            BreakDuration = options.CircuitBreakDuration,
            ShouldHandle = args => ValueTask.FromResult(IsTransient(args.Outcome)),
        });

        builder.AddTimeout(options.AttemptTimeout);
    }

    public static ResiliencePipeline<HttpResponseMessage> Build(HzResilienceOptions? options = null)
    {
        var builder = new ResiliencePipelineBuilder<HttpResponseMessage>();
        Configure(builder, options);
        return builder.Build();
    }

    /// <summary>A handler wrapping <paramref name="inner"/> with the pipeline (tests, or manual HttpClient setup).</summary>
    public static DelegatingHandler CreateHandler(HttpMessageHandler inner, HzResilienceOptions? options = null) =>
        new ResilienceHandler(Build(options)) { InnerHandler = inner ?? throw new ArgumentNullException(nameof(inner)) };

    /// <summary>5xx, 408, connection failures and attempt timeouts (never 429 or other 4xx).</summary>
    public static bool IsTransient(Outcome<HttpResponseMessage> outcome) => outcome switch
    {
        { Exception: HttpRequestException } => true,
        { Exception: TimeoutRejectedException } => true,
        { Result: { } response } => (int)response.StatusCode >= 500 || response.StatusCode == HttpStatusCode.RequestTimeout,
        _ => false,
    };
}
