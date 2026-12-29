using System.Text.Json.Serialization;

namespace Liascape.Web;

// A refused request's body, for every refusal that says more than its words (a plain `{error}` stays one). The UI reads it in
// app/ui/src/api/client.ts apiError. `SignIn`: the action needs the Steam sign-in; `CooldownMs`: how long Steam's cooldown has
// left (429); `Reason`: which kind of input GET /workshop/author couldn't take. What doesn't apply is left out, never null.
[ApiShape] public sealed record ErrorAnswer(string Error,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? SignIn = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] long? CooldownMs = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Reason = null);
