# Service configuration and public contracts

A `WirePreset` describes a public service plane. Inspect its provider and
wire identities, base URL, relative routes, resource requirements, typed
quirks, supported authentication mechanisms, and public headers before
loading credentials. A route describes the service operation. Model
capabilities are declared separately for the model the host binds.

Presets contain no credentials and do not create profiles themselves. Feed a
descriptor into the canonical profile builder, then choose authentication and
transport explicitly:

The compiled [Responses quickstart](../../README.md#make-a-request) shows a
complete manual configuration. The OpenAI README shows the preset form, using
the same `.build()` → service binding → model binding sequence.

The builder validates the merged profile and checks the chosen authentication
against the preset's credential-free requirements. For custom deployments,
provide provider, wire, base URL and relative routes directly to
`VendorProfile::builder()`. A preset is optional when binding a port.

OpenAI generation profiles contain the routes their wire uses. For native
jobs bind the Batch preset and a separate Files port. Bind Images and Audio
through the Media preset. Bedrock's runtime and job control planes have
different origins. Follow the [operation matrix](inference.md) for adapters
that require separately provisioned file, object storage, or realtime resources.

## Optional schemas

Public identifiers, execution modes, modality limits and capability descriptors
serialize independently of Schemars. Enable `schema` on `norte-core`,
`norte-types` or the facade to describe their JSON form using
`schemars::schema_for!`. Use input and output schema settings separately when
a type accepts multiple spellings and emits one canonical form, as with
hex digests and header names. `AuthRequirement` describes where a credential
goes. Its serialization carries no credential value.

Enable `schema` to generate argument schemas from typed Rust tools.
An explicit tool schema is available through `AnyFunction::parameters_schema`
as a borrowed JSON value and through `ToolSpec`. JSON tool declarations and
provider-native tool records can therefore be used in a build without
Schemars.
