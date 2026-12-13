# Service configuration and public contracts

A `WirePreset` describes a public service plane. Inspect its provider and
wire identities, base URL, relative routes, resource requirements, typed
quirks, supported authentication mechanisms, and public headers before
loading credentials. A route describes the service operation. Model
capabilities are declared separately for the model the host binds.

Presets contain no credentials and do not create profiles themselves. Feed a
descriptor into the canonical profile builder, then choose authentication and
transport explicitly:

The compiled [Responses quickstart](https://github.com/JeanVydes/Norte/blob/main/README.md#make-a-request) and the
[cookbook](https://github.com/JeanVydes/Norte/tree/main/examples/cookbook) show manual configuration. The
cookbook has a separate preset section explaining how to inspect and
customize descriptors using the same service and model binding sequence.

The builder validates the merged profile and checks the chosen authentication
against the preset's credential-free requirements. For custom deployments,
provide provider, wire, base URL and relative routes directly to
`VendorProfile::builder()`. A preset is optional when binding a port. It does
not select a model, declare model capabilities, construct an adapter or
install a transport.

OpenAI generation profiles contain the routes their wire uses. For native
jobs configure the Batch and any required Files routes, then bind the Files
port separately. Configure Images and Audio routes for the service plane
that owns them. A credential-free preset can describe those routes, but
manual profiles use the same adapter path. Bedrock's runtime and job-control
planes have different origins. Follow the [operation matrix](inference.md)
for adapters that require separately provisioned files, object storage or
realtime resources.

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
