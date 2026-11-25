(() => {
  const definitions = new Map();
  const instances = new Map();

  function ownerFor(key, value) {
    for (const definition of definitions.values()) {
      if (definition[key]?.includes(value)) return instances.get(definition.id) || null;
    }
    return null;
  }

  window.MoeKooModules = {
    register(definition) {
      if (!definition?.id || !Array.isArray(definition.views) || typeof definition.create !== "function") {
        throw new Error("模块必须提供 id、views 和 create");
      }
      if (definitions.has(definition.id)) throw new Error(`模块已注册: ${definition.id}`);
      definitions.set(definition.id, definition);
    },

    createAll(context) {
      instances.clear();
      definitions.forEach((definition, id) => instances.set(id, definition.create(context)));
    },

    get(id) {
      return instances.get(id) || null;
    },

    definition(id) {
      return definitions.get(id) || null;
    },

    forView(view) {
      for (const definition of definitions.values()) {
        if (definition.views.includes(view)) return instances.get(definition.id) || null;
      }
      return null;
    },

    forAction(action) {
      return ownerFor("actions", action);
    },

    forForm(formId) {
      return ownerFor("forms", formId);
    },

    forChange(target) {
      return ownerFor("changes", target);
    },

    forModal(type) {
      return ownerFor("modals", type);
    },

    authProviders() {
      return [...instances.values()].filter((instance) => instance?.auth?.id);
    },

    navItems() {
      return [...definitions.values()].flatMap((definition) => definition.navItems || []);
    },

    hasView(view) {
      return [...definitions.values()].some((definition) => definition.views.includes(view));
    },
  };
})();
