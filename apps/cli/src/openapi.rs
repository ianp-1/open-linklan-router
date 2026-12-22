use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdempotencyHeader {
    None,
    Required(&'static str),
    Optional(&'static str),
}

impl IdempotencyHeader {
    pub fn header_name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Required(name) | Self::Optional(name) => Some(name),
        }
    }

    pub fn is_required(self) -> bool {
        matches!(self, Self::Required(_))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EndpointSpec {
    pub method: &'static str,
    pub path: &'static str,
    pub operation_id: &'static str,
    pub summary: &'static str,
    pub tag: &'static str,
    pub idempotent: bool,
    pub idempotency_header: IdempotencyHeader,
    pub has_body: bool,
    pub deprecated: bool,
}

include!(concat!(env!("OUT_DIR"), "/openapi_index.rs"));

pub fn all_endpoints() -> &'static [EndpointSpec] {
    OPENAPI_ENDPOINTS
}

fn normalize_path_cow(path: &str) -> Cow<'_, str> {
    let without_query = path.split('?').next().unwrap_or(path).trim();
    if without_query.starts_with('/') {
        Cow::Borrowed(without_query)
    } else {
        Cow::Owned(format!("/{without_query}"))
    }
}

pub fn normalize_path(path: &str) -> String {
    normalize_path_cow(path).into_owned()
}

fn exact_path_range(norm: &str) -> &'static [EndpointSpec] {
    let start = OPENAPI_ENDPOINTS.partition_point(|ep| ep.path < norm);
    let mut end = start;
    while end < OPENAPI_ENDPOINTS.len() && OPENAPI_ENDPOINTS[end].path == norm {
        end += 1;
    }
    &OPENAPI_ENDPOINTS[start..end]
}

pub fn find_endpoint(method: &str, concrete_path: &str) -> Option<&'static EndpointSpec> {
    let method = method.trim();
    let norm = normalize_path_cow(concrete_path);

    if let Some(exact) = exact_path_range(&norm)
        .iter()
        .find(|ep| ep.method.eq_ignore_ascii_case(method))
    {
        return Some(exact);
    }

    OPENAPI_ENDPOINTS
        .iter()
        .find(|ep| ep.method.eq_ignore_ascii_case(method) && path_matches_template(&norm, ep.path))
}

pub fn find_endpoints_by_path(concrete_path: &str) -> Vec<&'static EndpointSpec> {
    let norm = normalize_path_cow(concrete_path);
    let exact = exact_path_range(&norm);
    if !exact.is_empty() {
        return exact.iter().collect();
    }
    OPENAPI_ENDPOINTS
        .iter()
        .filter(|ep| path_matches_template(&norm, ep.path))
        .collect()
}

pub fn idempotency_header_for(method: &str, concrete_path: &str) -> IdempotencyHeader {
    find_endpoint(method, concrete_path)
        .map_or(IdempotencyHeader::None, |spec| spec.idempotency_header)
}

pub fn is_path_idempotent(method: &str, concrete_path: &str) -> bool {
    if let Some(spec) = find_endpoint(method, concrete_path) {
        return spec.idempotent;
    }
    let m = method.trim();
    m.eq_ignore_ascii_case("GET") || m.eq_ignore_ascii_case("HEAD")
}

pub fn path_matches_template(concrete: &str, template: &str) -> bool {
    let mut c_iter = concrete.trim_matches('/').split('/');
    let mut t_iter = template.trim_matches('/').split('/');
    loop {
        match (c_iter.next(), t_iter.next()) {
            (None, None) => return true,
            (Some(c), Some(t)) => {
                if t.starts_with('{') && t.ends_with('}') && t.len() > 2 {
                    if c.is_empty() {
                        return false;
                    }
                } else if c != t {
                    return false;
                }
            }
            _ => return false,
        }
    }
}
