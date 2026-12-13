import React from 'react';
import { createRoot } from 'react-dom/client';
// Establish Tailwind's layer order before App imports any component styles.
import './styles.css';
import App from './App';
import { installFrontendLogBridge } from './utils/frontendLogBridge';

installFrontendLogBridge();

const root = createRoot(document.getElementById('root')!);
root.render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
