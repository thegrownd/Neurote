use neuroute_core::auth::{AuthPrincipal, Permission, Role};
use neuroute_core::error::CoreError;
use uuid::Uuid;

/// Complete list of backend RBAC permissions (`NFR-SEC-007`).
pub const ALL_PERMISSIONS: &[Permission] = &[
    Permission::ProvidersRead,
    Permission::ProvidersWrite,
    Permission::ProvidersTest,
    Permission::ModelsRead,
    Permission::ModelsWrite,
    Permission::RoutingPoliciesRead,
    Permission::RoutingPoliciesWrite,
    Permission::ApiKeysRead,
    Permission::ApiKeysWrite,
    Permission::UsageRead,
    Permission::AuditLogsRead,
    Permission::OrganizationsRead,
    Permission::OrganizationsWrite,
    Permission::ProjectsRead,
    Permission::ProjectsWrite,
    Permission::UsersRead,
    Permission::UsersWrite,
    Permission::SettingsRead,
    Permission::SettingsWrite,
    Permission::PlaygroundUse,
];

/// Evaluates whether a canonical [`Role`] holds a given [`Permission`].
#[must_use]
pub const fn has_permission(role: Role, permission: Permission) -> bool {
    match role {
        Role::SystemAdmin => true,
        Role::OrganizationAdmin => matches!(
            permission,
            Permission::ProvidersRead
                | Permission::ProvidersTest
                | Permission::ModelsRead
                | Permission::RoutingPoliciesRead
                | Permission::RoutingPoliciesWrite
                | Permission::ApiKeysRead
                | Permission::ApiKeysWrite
                | Permission::UsageRead
                | Permission::AuditLogsRead
                | Permission::OrganizationsRead
                | Permission::ProjectsRead
                | Permission::ProjectsWrite
                | Permission::UsersRead
                | Permission::UsersWrite
                | Permission::SettingsRead
                | Permission::PlaygroundUse
        ),
        Role::Developer => matches!(
            permission,
            Permission::ProvidersRead
                | Permission::ModelsRead
                | Permission::RoutingPoliciesRead
                | Permission::RoutingPoliciesWrite
                | Permission::ApiKeysRead
                | Permission::ApiKeysWrite
                | Permission::UsageRead
                | Permission::OrganizationsRead
                | Permission::ProjectsRead
                | Permission::SettingsRead
                | Permission::PlaygroundUse
        ),
        Role::Viewer => matches!(
            permission,
            Permission::ProvidersRead
                | Permission::ModelsRead
                | Permission::RoutingPoliciesRead
                | Permission::ApiKeysRead
                | Permission::UsageRead
                | Permission::AuditLogsRead
                | Permission::OrganizationsRead
                | Permission::ProjectsRead
                | Permission::SettingsRead
        ),
        Role::AnonymousApiClient => false,
    }
}

/// Returns the list of permission identifiers granted to `role`.
#[must_use]
pub fn permissions_for_role(role: Role) -> Vec<&'static str> {
    ALL_PERMISSIONS
        .iter()
        .copied()
        .filter(|&perm| has_permission(role, perm))
        .map(Permission::as_str)
        .collect()
}

/// Strictly enforces backend RBAC permissions and cross-organization tenant isolation (`AC-025`).
///
/// # Errors
/// Returns [`CoreError::Forbidden`] when the role lacks `permission` or attempts to access a
/// resource belonging to a different organization.
pub fn authorize(
    principal: &AuthPrincipal,
    permission: Permission,
    target_org_id: Option<Uuid>,
) -> Result<(), CoreError> {
    if !has_permission(principal.role, permission) {
        return Err(CoreError::Forbidden(format!(
            "Role '{}' does not have permission '{}'.",
            principal.role,
            permission.as_str()
        )));
    }

    if !principal.role.is_system_admin() {
        if let Some(target_org) = target_org_id {
            match principal.organization_id {
                Some(principal_org) if principal_org == target_org => {}
                _ => {
                    return Err(CoreError::Forbidden(
                        "Cross-organization resource access is forbidden.".to_owned(),
                    ));
                }
            }
        }
    }

    Ok(())
}
